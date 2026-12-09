//! Windows personalization queries used by the application appearance setting.
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows::core::w;

/// Read the current "AppsUseLightTheme" personalization value. Older or
/// unreadable configurations keep the application's default dark appearance.
pub fn system_uses_light_theme() -> bool {
    let mut value = 0_u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: fixed HKCU/Registry64 identity, bounded DWORD output. RegGetValue
    // opens/closes its subkey internally and retains no pointer after this call.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    status != ERROR_FILE_NOT_FOUND && value != 0
}
