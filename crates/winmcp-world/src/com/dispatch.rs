//! The one thin late-bound COM helper: property gets and method calls by
//! name, through IDispatch::GetIDsOfNames and Invoke. See "The COM cost in
//! Rust" in the whitepaper. Early-bound interfaces, such as the shell's, use
//! the typed `windows` crate calls instead.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPPARAMS, IDispatch,
};
use windows::Win32::System::Variant::{
    VAR_CHANGE_FLAGS, VARENUM, VARIANT, VT_BOOL, VT_BSTR, VT_DISPATCH, VT_EMPTY, VT_I4,
    VariantChangeType, VariantClear,
};
use windows::core::{BSTR, GUID, HSTRING, Interface, PCWSTR};

/// LOCALE_USER_DEFAULT: names and values in the person's own locale.
const LOCALE: u32 = 0x0400;

/// An owned VARIANT, cleared on drop.
#[repr(transparent)]
pub struct Variant(pub VARIANT);

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: the VARIANT is ours and well formed
        let _ = unsafe { VariantClear(&mut self.0) };
    }
}

impl Variant {
    pub fn empty() -> Self {
        Self(VARIANT::default())
    }

    fn with(vt: VARENUM, set: impl FnOnce(&mut VARIANT)) -> Self {
        let mut v = VARIANT::default();
        // SAFETY: a fresh VARIANT. Setting vt and the matching union field is
        // the documented way to fill one.
        unsafe { (*v.Anonymous.Anonymous).vt = vt };
        set(&mut v);
        Self(v)
    }

    pub fn str(s: &str) -> Self {
        Self::with(VT_BSTR, |v| unsafe {
            (*v.Anonymous.Anonymous).Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
        })
    }

    pub fn i32(n: i32) -> Self {
        Self::with(VT_I4, |v| unsafe {
            (*v.Anonymous.Anonymous).Anonymous.lVal = n;
        })
    }

    pub fn bool(b: bool) -> Self {
        Self::with(VT_BOOL, |v| unsafe {
            (*v.Anonymous.Anonymous).Anonymous.boolVal = VARIANT_BOOL(if b { -1 } else { 0 });
        })
    }

    pub fn vt(&self) -> VARENUM {
        // SAFETY: vt is valid in every VARIANT
        unsafe { self.0.Anonymous.Anonymous.vt }
    }

    fn changed(&self, vt: VARENUM) -> windows::core::Result<Variant> {
        let mut out = Variant::empty();
        unsafe { VariantChangeType(&mut out.0, &self.0, VAR_CHANGE_FLAGS(0), vt)? };
        Ok(out)
    }

    /// The value as text, as COM itself would convert it.
    pub fn to_text(&self) -> windows::core::Result<String> {
        if self.vt() == VT_EMPTY {
            return Ok(String::new());
        }
        let v = self.changed(VT_BSTR)?;
        // SAFETY: VariantChangeType made it a BSTR
        Ok(unsafe {
            v.0.Anonymous
                .Anonymous
                .Anonymous
                .bstrVal
                .display()
                .to_string()
        })
    }

    pub fn to_i32(&self) -> windows::core::Result<i32> {
        let v = self.changed(VT_I4)?;
        Ok(unsafe { v.0.Anonymous.Anonymous.Anonymous.lVal })
    }

    /// The object, if the value is one.
    pub fn to_dispatch(&self) -> Option<IDispatch> {
        if self.vt() != VT_DISPATCH {
            return None;
        }
        // SAFETY: vt says the union holds an IDispatch. Clone adds a reference.
        unsafe { (*self.0.Anonymous.Anonymous.Anonymous.pdispVal).clone() }
    }
}

fn dispid(obj: &IDispatch, name: &str) -> windows::core::Result<i32> {
    let wide = HSTRING::from(name);
    let names = [PCWSTR(wide.as_ptr())];
    let mut id = 0;
    unsafe { obj.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, LOCALE, &mut id)? };
    Ok(id)
}

fn invoke(
    obj: &IDispatch,
    name: &str,
    flags: DISPATCH_FLAGS,
    args: Vec<Variant>,
) -> windows::core::Result<Variant> {
    let id = dispid(obj, name)?;
    // IDispatch takes the arguments last to first
    let mut args = args;
    args.reverse();
    let params = DISPPARAMS {
        // Variant is repr(transparent), so the Vec is an array of VARIANTs
        rgvarg: args.as_mut_ptr() as *mut VARIANT,
        rgdispidNamedArgs: std::ptr::null_mut(),
        cArgs: args.len() as u32,
        cNamedArgs: 0,
    };
    let mut out = Variant::empty();
    unsafe {
        obj.Invoke(
            id,
            &GUID::zeroed(),
            LOCALE,
            flags,
            &params,
            Some(&mut out.0),
            None,
            None,
        )?
    };
    Ok(out)
}

/// Reads property `name`.
pub fn get(obj: &IDispatch, name: &str) -> windows::core::Result<Variant> {
    invoke(obj, name, DISPATCH_PROPERTYGET, Vec::new())
}

/// Calls method `name`, or reads an indexed property such as `Item(1)`.
pub fn call(obj: &IDispatch, name: &str, args: Vec<Variant>) -> windows::core::Result<Variant> {
    invoke(obj, name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args)
}

/// The object behind a ProgID, such as `Scripting.Dictionary`.
pub fn create(progid: &str) -> windows::core::Result<IDispatch> {
    use windows::Win32::System::Com::{CLSCTX_ALL, CLSIDFromProgID, CoCreateInstance};
    unsafe {
        let clsid = CLSIDFromProgID(&HSTRING::from(progid))?;
        CoCreateInstance::<_, IDispatch>(&clsid, None, CLSCTX_ALL)?.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_scripting_dictionary() {
        super::super::join_mta();
        let dict = create("Scripting.Dictionary").unwrap();
        call(&dict, "Add", vec![Variant::str("answer"), Variant::i32(42)]).unwrap();
        call(&dict, "Add", vec![Variant::str("on"), Variant::bool(true)]).unwrap();
        assert_eq!(get(&dict, "Count").unwrap().to_i32().unwrap(), 2);
        let item = call(&dict, "Item", vec![Variant::str("answer")]).unwrap();
        assert_eq!(item.to_i32().unwrap(), 42);
        assert_eq!(item.to_text().unwrap(), "42");
        assert!(item.to_dispatch().is_none());
        assert!(get(&dict, "NoSuchProperty").is_err());
    }
}
