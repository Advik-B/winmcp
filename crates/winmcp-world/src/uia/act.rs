//! Tier 1: UIA control patterns. None of these need focus or move the
//! cursor. See "Action resolution tiers" in the whitepaper.

use uiautomation::UIElement;
use uiautomation::patterns::{
    UIExpandCollapsePattern, UIInvokePattern, UILegacyIAccessiblePattern, UIScrollItemPattern,
    UISelectionItemPattern, UITogglePattern, UIValuePattern,
};
use uiautomation::types::ToggleState;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use super::UiaError;
use super::cache::{self, Lookup};

/// UIA_E_ELEMENTNOTAVAILABLE: the control is gone from the app.
const ELEMENT_NOT_AVAILABLE: i32 = 0x8004_0201_u32 as i32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Invoke,
    SetValue(String),
    Toggle,
    Select,
    Expand,
    Collapse,
    ScrollIntoView,
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::Invoke => "invoke",
            Action::SetValue(_) => "set_value",
            Action::Toggle => "toggle",
            Action::Select => "select",
            Action::Expand => "expand",
            Action::Collapse => "collapse",
            Action::ScrollIntoView => "scroll_into_view",
        }
    }
}

/// Runs `action` on element `element` of the last element map of `window`,
/// and says what happened.
pub fn act(window: &str, element: &str, action: &Action) -> Result<String, UiaError> {
    match element.chars().next() {
        Some('v') => return Err(UiaError::NotUia(element.into(), "vision")),
        Some('c') => return Err(UiaError::NotUia(element.into(), "COM")),
        _ => {}
    }
    // the cached element is an MTA object, so this thread must be in the MTA
    // too. S_FALSE (already in) is fine.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let el = cache::get(window, element).map_err(|e| match e {
        Lookup::NoMap => UiaError::NoMap(window.into()),
        Lookup::NoElement => UiaError::NoElement(element.into()),
    })?;
    run(&el, action).map_err(|e| match e {
        Step::Unsupported => UiaError::Unsupported {
            element: element.into(),
            action: action.name(),
        },
        Step::Uia(e) if is_gone(&e) => UiaError::Gone(element.into()),
        Step::Uia(e) => UiaError::Failed(e.to_string()),
    })
}

enum Step {
    Unsupported,
    Uia(uiautomation::Error),
}

impl From<uiautomation::Error> for Step {
    fn from(e: uiautomation::Error) -> Self {
        Step::Uia(e)
    }
}

fn is_gone(e: &uiautomation::Error) -> bool {
    e.result().is_some_and(|hr| hr.0 == ELEMENT_NOT_AVAILABLE)
}

/// The pattern, or Unsupported. Windows reports a missing pattern as a null
/// pointer or as an error, depending on the provider, so anything but a dead
/// element counts as unsupported.
fn pattern<T>(el: &UIElement) -> Result<T, Step>
where
    T: uiautomation::patterns::UIPattern
        + TryFrom<windows::core::IUnknown, Error = uiautomation::Error>,
{
    el.get_pattern::<T>().map_err(|e| {
        if is_gone(&e) {
            Step::Uia(e)
        } else {
            Step::Unsupported
        }
    })
}

fn run(el: &UIElement, action: &Action) -> Result<String, Step> {
    Ok(match action {
        Action::Invoke => {
            match pattern::<UIInvokePattern>(el) {
                Ok(p) => p.invoke()?,
                Err(Step::Unsupported) => {
                    pattern::<UILegacyIAccessiblePattern>(el)?.do_default_action()?
                }
                Err(e) => return Err(e),
            }
            "invoked".into()
        }
        Action::SetValue(text) => {
            match pattern::<UIValuePattern>(el) {
                Ok(p) => p.set_value(text)?,
                Err(Step::Unsupported) => {
                    pattern::<UILegacyIAccessiblePattern>(el)?.set_value(text)?
                }
                Err(e) => return Err(e),
            }
            "set the value".into()
        }
        Action::Toggle => {
            let p = pattern::<UITogglePattern>(el)?;
            let before = p.get_toggle_state()?;
            p.toggle()?;
            // some providers, such as the Win32 check box proxy, toggle
            // later, so a read right away still sees the old state
            let mut now = p.get_toggle_state()?;
            for _ in 0..20 {
                if now != before {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
                now = p.get_toggle_state()?;
            }
            let state = match now {
                ToggleState::On => "on",
                ToggleState::Off => "off",
                _ => "indeterminate",
            };
            format!("toggled, now {state}")
        }
        Action::Select => {
            pattern::<UISelectionItemPattern>(el)?.select()?;
            "selected".into()
        }
        Action::Expand => {
            pattern::<UIExpandCollapsePattern>(el)?.expand()?;
            "expanded".into()
        }
        Action::Collapse => {
            pattern::<UIExpandCollapsePattern>(el)?.collapse()?;
            "collapsed".into()
        }
        Action::ScrollIntoView => {
            pattern::<UIScrollItemPattern>(el)?.scroll_into_view()?;
            "scrolled into view".into()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_map_first() {
        let err = act("0xnope", "e1", &Action::Invoke).unwrap_err();
        assert!(matches!(err, UiaError::NoMap(_)), "{err}");
        assert!(err.to_string().contains("mode `elements`"));
    }

    #[test]
    fn vision_and_com_ids_are_refused() {
        for id in ["v3", "c1"] {
            let err = act("0x1", id, &Action::Invoke).unwrap_err();
            assert!(matches!(err, UiaError::NotUia(..)), "{err}");
        }
    }

    #[test]
    fn gone_is_told_apart() {
        let gone = uiautomation::Error::from(windows::core::Error::from_hresult(
            windows::core::HRESULT(ELEMENT_NOT_AVAILABLE),
        ));
        assert!(is_gone(&gone));
        let other = uiautomation::Error::new(uiautomation::errors::ERR_NULL_PTR, "null");
        assert!(!is_gone(&other));
    }
}
