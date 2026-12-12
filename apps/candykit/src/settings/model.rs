//! Settings constants and appearance-change diff model used by `appearance`
//! and `theme::engine`.

pub(crate) const IDLE_ACTIONS: [&str; 7] = [
    candykit_core::automation::ACTION_SLEEP,
    candykit_core::automation::ACTION_HIBERNATE,
    candykit_core::automation::ACTION_SCREEN_OFF,
    candykit_core::automation::ACTION_LOCK,
    candykit_core::automation::ACTION_SHUTDOWN,
    candykit_core::automation::ACTION_RESTART,
    candykit_core::automation::ACTION_LOGOFF,
];

/// Tracks which wallpaper / cursor sides changed so `theme::engine` applies
/// only the modified side(s). Index 0 = light, 1 = dark.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct AppearanceChanges {
    pub wallpaper: [bool; 2],
    pub cursor: [bool; 2],
}

impl AppearanceChanges {
    pub const ALL: Self = Self {
        wallpaper: [true, true],
        cursor: [true, true],
    };

    pub fn any(self) -> bool {
        self.wallpaper[0] || self.wallpaper[1] || self.cursor[0] || self.cursor[1]
    }

    pub fn merge(&mut self, other: Self) {
        for side in 0..2 {
            self.wallpaper[side] |= other.wallpaper[side];
            self.cursor[side] |= other.cursor[side];
        }
    }
}
