//! Native COM UI Automation provider tree for Yap's Direct2D windows.
//!
//! Gives screen readers and `WinUiaHarness` full access to every active control (`InvokePattern`,
//! `SelectionItemPattern`, `TogglePattern`, `ValuePattern`, `ControlType`, `AutomationId`, `Name`,
//! and `BoundingRectangle`) while hiding inactive tab controls and wrapping the real child `EDIT`
//! HWNDs (`HistorySearchBox`, `OnboardingSandbox`) as override providers so native `TextPattern`
//! and focus keep working seamlessly.

#![cfg(windows)]
#![allow(non_upper_case_globals)]

use std::ffi::c_void;

use windows::core::{implement, w, AsImpl, Interface, Result, BSTR, VARIANT};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::VT_I4;
use windows::Win32::UI::Accessibility::{
    IInvokeProvider, IInvokeProvider_Impl, IRawElementProviderFragment,
    IRawElementProviderFragmentRoot, IRawElementProviderFragmentRoot_Impl,
    IRawElementProviderFragment_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl,
    ISelectionItemProvider, ISelectionItemProvider_Impl, IToggleProvider, IToggleProvider_Impl,
    IValueProvider, IValueProvider_Impl, NavigateDirection, NavigateDirection_FirstChild,
    NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent,
    NavigateDirection_PreviousSibling, ProviderOptions, ProviderOptions_OverrideProvider,
    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading, ToggleState,
    ToggleState_Off, ToggleState_On, UiaAppendRuntimeId, UiaHostProviderFromHwnd,
    UiaReturnRawElementProvider, UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_InvokePatternId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_NamePropertyId, UIA_ProgressBarControlTypeId, UIA_PROPERTY_ID,
    UIA_SelectionItemPatternId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
    UIA_TogglePatternId, UIA_ValuePatternId, UiaRect, UIA_PATTERN_ID,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW, PostMessageW, SetWindowTextW, WM_APP};

use crate::layout::ControlKind;
use crate::window::{with_window_data, WM_UIA_ACTION};

pub const WM_UIA_EDIT_CHANGED: u32 = WM_APP + 0x54;

#[derive(Clone)]
pub struct UiaNodeInfo {
    pub index: usize,
    pub runtime_id: i32,
    pub id: String,
    pub kind: ControlKind,
    pub automation_id: Option<String>,
    pub automation_name: String,
    pub value: Option<String>,
    pub rect_px: RECT,
    pub enabled: bool,
    pub selected: bool,
    pub toggle_on: Option<bool>,
    pub focusable: bool,
    pub has_action: bool,
    pub parent_index: Option<usize>,
    pub child_indices: Vec<usize>,
    pub edit_hwnd: isize,
}

pub fn handle_wm_getobject(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 as i32 != -25 {
        // UiaRootObjectId == -25 (0xFFFFFFE7)
        return None;
    }
    let provider: IRawElementProviderSimple = RootProvider { hwnd: hwnd.0 as isize }.into();
    let res = unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) };
    Some(res)
}

pub fn handle_edit_wm_getobject(
    edit_hwnd: HWND,
    owner_hwnd: HWND,
    automation_id: &'static str,
    automation_name: &'static str,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != -25 {
        return None;
    }
    let provider: IRawElementProviderSimple = EditOverrideProvider {
        edit_hwnd: edit_hwnd.0 as isize,
        owner_hwnd: owner_hwnd.0 as isize,
        automation_id,
        automation_name,
    }
    .into();
    let res = unsafe { UiaReturnRawElementProvider(edit_hwnd, wparam, lparam, &provider) };
    Some(res)
}

fn control_type_id(kind: ControlKind) -> i32 {
    match kind {
        ControlKind::Group => UIA_GroupControlTypeId.0,
        ControlKind::Text => UIA_TextControlTypeId.0,
        ControlKind::TabItem => UIA_TabItemControlTypeId.0,
        ControlKind::Button => UIA_ButtonControlTypeId.0,
        ControlKind::Toggle => UIA_CheckBoxControlTypeId.0,
        ControlKind::ComboBox => UIA_ComboBoxControlTypeId.0,
        ControlKind::List => UIA_ListControlTypeId.0,
        ControlKind::ListItem => UIA_ListItemControlTypeId.0,
        ControlKind::Edit => UIA_EditControlTypeId.0,
        ControlKind::ProgressBar => UIA_ProgressBarControlTypeId.0,
    }
}

fn client_rect_to_screen(hwnd: HWND, r: RECT) -> UiaRect {
    let mut tl = POINT { x: r.left, y: r.top };
    let mut br = POINT { x: r.right, y: r.bottom };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut tl);
        let _ = ClientToScreen(hwnd, &mut br);
    }
    UiaRect {
        left: tl.x as f64,
        top: tl.y as f64,
        width: (br.x - tl.x).max(0) as f64,
        height: (br.y - tl.y).max(0) as f64,
    }
}

fn make_runtime_id(id: i32) -> Result<*mut SAFEARRAY> {
    unsafe {
        let sa = SafeArrayCreateVector(VT_I4, 0, 2);
        if sa.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        let values = [UiaAppendRuntimeId as i32, id];
        for (i, val) in values.iter().enumerate() {
            let idx = i as i32;
            let _ = SafeArrayPutElement(sa, &idx, val as *const i32 as *const c_void);
        }
        Ok(sa)
    }
}

fn node_fragment(owner_hwnd: isize, index: usize) -> Option<IRawElementProviderFragment> {
    let info = with_window_data(HWND(owner_hwnd as *mut c_void), |data| {
        data.uia_nodes.get(index).cloned()
    })??;
    Some(
        NodeProvider {
            owner_hwnd,
            node_id: info.id,
        }
        .into(),
    )
}

fn top_level_indices(owner_hwnd: isize) -> Vec<usize> {
    with_window_data(HWND(owner_hwnd as *mut c_void), |data| {
        data.uia_nodes
            .iter()
            .filter(|n| n.parent_index.is_none())
            .map(|n| n.index)
            .collect()
    })
    .unwrap_or_default()
}

fn find_node(owner_hwnd: isize, node_id: &str) -> Option<UiaNodeInfo> {
    with_window_data(HWND(owner_hwnd as *mut c_void), |data| {
        data.uia_nodes.iter().find(|n| n.id == node_id).cloned()
    })?
}

fn trigger_node(owner_hwnd: isize, node_id: &str, mode: u32) {
    let Some(info) = find_node(owner_hwnd, node_id) else {
        return;
    };
    unsafe {
        let _ = PostMessageW(
            HWND(owner_hwnd as *mut c_void),
            WM_UIA_ACTION,
            WPARAM(info.index),
            LPARAM(mode as isize),
        );
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct RootProvider {
    hwnd: isize,
}

impl IRawElementProviderSimple_Impl for RootProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, _pattern_id: UIA_PATTERN_ID) -> Result<windows::core::IUnknown> {
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property_id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        match property_id {
            UIA_ControlTypePropertyId => Ok(VARIANT::from(windows::Win32::UI::Accessibility::UIA_WindowControlTypeId.0)),
            UIA_NamePropertyId => {
                let title = with_window_data(HWND(self.hwnd as *mut c_void), |d| d.title())
                    .unwrap_or_else(|| "Yap".into());
                Ok(VARIANT::from(BSTR::from(title)))
            }
            _ => Ok(VARIANT::default()),
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut c_void)) }
    }
}

impl IRawElementProviderFragment_Impl for RootProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let roots = top_level_indices(self.hwnd);
        let idx = match direction {
            NavigateDirection_FirstChild => roots.first().copied(),
            NavigateDirection_LastChild => roots.last().copied(),
            _ => None,
        };
        idx.and_then(|i| node_fragment(self.hwnd, i))
            .ok_or_else(windows::core::Error::empty)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        unsafe {
            let _ = SetFocus(HWND(self.hwnd as *mut c_void));
        }
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        unsafe { self.cast() }
    }
}

impl IRawElementProviderFragmentRoot_Impl for RootProvider_Impl {
    fn ElementProviderFromPoint(&self, _x: f64, _y: f64) -> Result<IRawElementProviderFragment> {
        Err(windows::core::Error::empty())
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let focused = with_window_data(HWND(self.hwnd as *mut c_void), |d| {
            let fid = d.state.focused_id.as_deref()?;
            d.uia_nodes.iter().find(|n| n.id == fid).map(|n| n.index)
        })
        .flatten();
        focused
            .and_then(|i| node_fragment(self.hwnd, i))
            .ok_or_else(windows::core::Error::empty)
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    ISelectionItemProvider,
    IToggleProvider,
    IValueProvider
)]
struct NodeProvider {
    owner_hwnd: isize,
    node_id: String,
}

impl NodeProvider_Impl {
    fn info(&self) -> Option<UiaNodeInfo> {
        find_node(self.owner_hwnd, &self.node_id)
    }
}

impl IRawElementProviderSimple_Impl for NodeProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern_id: UIA_PATTERN_ID) -> Result<windows::core::IUnknown> {
        let Some(info) = self.info() else {
            return Err(windows::core::Error::empty());
        };
        let supported = match pattern_id {
            UIA_InvokePatternId => {
                info.has_action && matches!(info.kind, ControlKind::Button | ControlKind::TabItem | ControlKind::ComboBox)
            }
            UIA_SelectionItemPatternId => matches!(info.kind, ControlKind::TabItem | ControlKind::ListItem),
            UIA_TogglePatternId => info.kind == ControlKind::Toggle && info.toggle_on.is_some(),
            UIA_ValuePatternId => {
                (info.kind == ControlKind::ComboBox && info.value.is_some())
                    || (info.kind == ControlKind::Edit && info.edit_hwnd != 0)
            }
            _ => false,
        };
        if supported {
            unsafe { self.cast() }
        } else {
            Err(windows::core::Error::empty())
        }
    }

    fn GetPropertyValue(&self, property_id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let Some(info) = self.info() else {
            return Ok(VARIANT::default());
        };
        match property_id {
            UIA_ControlTypePropertyId => Ok(VARIANT::from(control_type_id(info.kind))),
            UIA_NamePropertyId => Ok(VARIANT::from(BSTR::from(info.automation_name))),
            UIA_AutomationIdPropertyId => match info.automation_id {
                Some(aid) => Ok(VARIANT::from(BSTR::from(aid))),
                None => Ok(VARIANT::default()),
            },
            UIA_IsEnabledPropertyId => Ok(VARIANT::from(info.enabled)),
            UIA_IsKeyboardFocusablePropertyId => Ok(VARIANT::from(info.focusable)),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => {
                Ok(VARIANT::from(info.kind != ControlKind::Group))
            }
            _ => Ok(VARIANT::default()),
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // Non-root fragment nodes must not return a child HWND's host provider here: UIA would
        // splice the child HWND's sibling chain (empty) into the fragment walk and drop every
        // sibling after the Edit control (OnboardingGetStarted, HistoryList, etc.).
        // The child EDIT HWND exposes its own EditOverrideProvider via WM_GETOBJECT.
        Err(windows::core::Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for NodeProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let Some(info) = self.info() else {
            return Err(windows::core::Error::empty());
        };
        let target: Option<IRawElementProviderFragment> = match direction {
            NavigateDirection_Parent => match info.parent_index {
                Some(pi) => node_fragment(self.owner_hwnd, pi),
                None => Some(RootProvider { hwnd: self.owner_hwnd }.into()),
            },
            NavigateDirection_FirstChild => info
                .child_indices
                .first()
                .and_then(|&i| node_fragment(self.owner_hwnd, i)),
            NavigateDirection_LastChild => info
                .child_indices
                .last()
                .and_then(|&i| node_fragment(self.owner_hwnd, i)),
            NavigateDirection_NextSibling | NavigateDirection_PreviousSibling => {
                let siblings = match info.parent_index {
                    Some(pi) => with_window_data(HWND(self.owner_hwnd as *mut c_void), |d| {
                        d.uia_nodes.get(pi).map(|p| p.child_indices.clone())
                    })
                    .flatten()
                    .unwrap_or_default(),
                    None => top_level_indices(self.owner_hwnd),
                };
                let pos = siblings.iter().position(|&i| i == info.index);
                let next_idx = pos.and_then(|p| {
                    if direction == NavigateDirection_NextSibling {
                        siblings.get(p + 1).copied()
                    } else {
                        p.checked_sub(1).and_then(|k| siblings.get(k).copied())
                    }
                });
                next_idx.and_then(|i| node_fragment(self.owner_hwnd, i))
            }
            _ => None,
        };
        target.ok_or_else(windows::core::Error::empty)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = self.info().map_or(1, |i| i.runtime_id);
        make_runtime_id(id)
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let Some(info) = self.info() else {
            return Ok(UiaRect::default());
        };
        Ok(client_rect_to_screen(HWND(self.owner_hwnd as *mut c_void), info.rect_px))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        trigger_node(self.owner_hwnd, &self.node_id, 2);
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(RootProvider { hwnd: self.owner_hwnd }.into())
    }
}

impl IInvokeProvider_Impl for NodeProvider_Impl {
    fn Invoke(&self) -> Result<()> {
        trigger_node(self.owner_hwnd, &self.node_id, 0);
        Ok(())
    }
}

impl ISelectionItemProvider_Impl for NodeProvider_Impl {
    fn Select(&self) -> Result<()> {
        trigger_node(self.owner_hwnd, &self.node_id, 1);
        Ok(())
    }

    fn AddToSelection(&self) -> Result<()> {
        self.Select()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Ok(())
    }

    fn IsSelected(&self) -> Result<windows::Win32::Foundation::BOOL> {
        Ok(self.info().is_some_and(|i| i.selected).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let Some(info) = self.info() else {
            return Err(windows::core::Error::empty());
        };
        if let Some(pi) = info.parent_index {
            if let Some(frag) = node_fragment(self.owner_hwnd, pi) {
                return frag.cast();
            }
        }
        Ok(RootProvider { hwnd: self.owner_hwnd }.into())
    }
}

impl IToggleProvider_Impl for NodeProvider_Impl {
    fn Toggle(&self) -> Result<()> {
        trigger_node(self.owner_hwnd, &self.node_id, 0);
        Ok(())
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let on = self.info().and_then(|i| i.toggle_on).unwrap_or(false);
        Ok(if on { ToggleState_On } else { ToggleState_Off })
    }
}

impl IValueProvider_Impl for NodeProvider_Impl {
    fn SetValue(&self, val: &windows::core::PCWSTR) -> Result<()> {
        let Some(info) = self.info() else {
            return Err(windows::core::Error::empty());
        };
        if info.kind == ControlKind::Edit && info.edit_hwnd != 0 {
            let hwnd = HWND(info.edit_hwnd as *mut c_void);
            let text = if val.is_null() { w!("") } else { *val };
            unsafe {
                let _ = SetWindowTextW(hwnd, text);
                let _ = PostMessageW(
                    HWND(self.owner_hwnd as *mut c_void),
                    WM_UIA_EDIT_CHANGED,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            Ok(())
        } else {
            Err(windows::core::Error::empty())
        }
    }

    fn Value(&self) -> Result<BSTR> {
        let Some(info) = self.info() else {
            return Ok(BSTR::default());
        };
        if info.kind == ControlKind::Edit && info.edit_hwnd != 0 {
            return Ok(BSTR::from(read_hwnd_text(HWND(info.edit_hwnd as *mut c_void))));
        }
        let text = info.value.unwrap_or_default();
        Ok(BSTR::from(text))
    }

    fn IsReadOnly(&self) -> Result<windows::Win32::Foundation::BOOL> {
        let is_edit = self
            .info()
            .is_some_and(|i| i.kind == ControlKind::Edit && i.edit_hwnd != 0);
        Ok((!is_edit).into())
    }
}

#[implement(IRawElementProviderSimple, IValueProvider)]
struct EditOverrideProvider {
    edit_hwnd: isize,
    owner_hwnd: isize,
    automation_id: &'static str,
    automation_name: &'static str,
}

impl IRawElementProviderSimple_Impl for EditOverrideProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(
            ProviderOptions_ServerSideProvider
                | ProviderOptions_OverrideProvider
                | ProviderOptions_UseComThreading,
        )
    }

    fn GetPatternProvider(&self, pattern_id: UIA_PATTERN_ID) -> Result<windows::core::IUnknown> {
        if pattern_id == UIA_ValuePatternId {
            unsafe { self.cast() }
        } else {
            Err(windows::core::Error::empty())
        }
    }

    fn GetPropertyValue(&self, property_id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        match property_id {
            UIA_AutomationIdPropertyId => Ok(VARIANT::from(BSTR::from(self.automation_id))),
            UIA_NamePropertyId => Ok(VARIANT::from(BSTR::from(self.automation_name))),
            UIA_ControlTypePropertyId => Ok(VARIANT::from(UIA_EditControlTypeId.0)),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => {
                Ok(VARIANT::from(true))
            }
            _ => Ok(VARIANT::default()),
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(HWND(self.edit_hwnd as *mut c_void)) }
    }
}

impl IValueProvider_Impl for EditOverrideProvider_Impl {
    fn SetValue(&self, val: &windows::core::PCWSTR) -> Result<()> {
        let hwnd = HWND(self.edit_hwnd as *mut c_void);
        let text = if val.is_null() { w!("") } else { *val };
        unsafe {
            let _ = SetWindowTextW(hwnd, text);
            let _ = PostMessageW(
                HWND(self.owner_hwnd as *mut c_void),
                WM_UIA_EDIT_CHANGED,
                WPARAM(0),
                LPARAM(0),
            );
        }
        Ok(())
    }

    fn Value(&self) -> Result<BSTR> {
        let hwnd = HWND(self.edit_hwnd as *mut c_void);
        let text = read_hwnd_text(hwnd);
        Ok(BSTR::from(text))
    }

    fn IsReadOnly(&self) -> Result<windows::Win32::Foundation::BOOL> {
        Ok(false.into())
    }
}

pub fn read_hwnd_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let got = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

// Keep unused imports clean across targets.
#[allow(dead_code)]
fn _keep_as_impl<T: windows::core::IUnknownImpl>(_: &impl AsImpl<T>) {}
