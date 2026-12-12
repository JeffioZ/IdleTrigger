//! Immutable, process-lifetime palettes keyed by the user's system colors.
use crate::theme::Palette;
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicPtr, Ordering},
};
static ACTIVE: AtomicPtr<Palette> = AtomicPtr::new(std::ptr::null_mut());
static CACHE: LazyLock<Mutex<std::collections::HashMap<[u32; 4], &'static Palette>>> =
    LazyLock::new(Default::default);
pub fn palette() -> Option<&'static Palette> {
    unsafe { ACTIVE.load(Ordering::SeqCst).as_ref() }
}
/// Returns true when Windows High Contrast mode is active.
pub fn active() -> bool {
    !ACTIVE.load(Ordering::SeqCst).is_null()
}

pub fn refresh() -> bool {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let next = unsafe {
        let mut state = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            state.cbSize,
            Some((&mut state as *mut HIGHCONTRASTW).cast()),
            Default::default(),
        )
        .is_ok()
            && state.dwFlags & HCF_HIGHCONTRASTON != Default::default()
        {
            let colors = [
                COLOR_WINDOW,
                COLOR_WINDOWTEXT,
                COLOR_HIGHLIGHT,
                COLOR_HIGHLIGHTTEXT,
            ]
            .map(|index| GetSysColor(index));
            let mut cache = crate::runtime::lock(&CACHE);
            let value = cache
                .entry(colors)
                .or_insert_with(|| Box::leak(Box::new(from_colors(colors))));
            *value as *const Palette as *mut Palette
        } else {
            std::ptr::null_mut()
        }
    };
    ACTIVE.swap(next, Ordering::SeqCst) != next
}

fn from_colors([bg, text, selected, selected_text]: [u32; 4]) -> Palette {
    Palette {
        window_bg: bg,
        surface: bg,
        elevated: bg,
        hover_surface: bg,
        border: text,
        text,
        text2: text,
        muted: text,
        accent: selected,
        danger_bg: selected,
        danger_pressed: selected,
        danger_text: selected_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn high_contrast_uses_system_pairs() {
        let p = from_colors([1, 2, 3, 4]);
        assert_eq!((p.hover_surface, p.text), (1, 2));
        assert_eq!((p.danger_bg, p.danger_text), (3, 4));
    }
}
