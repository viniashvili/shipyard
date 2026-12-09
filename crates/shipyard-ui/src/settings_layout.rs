//! Fixed geometry of the Settings shell. All values are plain px and
//! independent of the open group, density and font size: only the sections inside may change with those.

/// Window width at or below which the nav becomes a tab row above the body.
pub const NARROW_MAX: f32 = 760.0;

/// How the Settings shell is arranged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SettingsLayout {
    /// Nav left, body right, both fixed-width and centred.
    Wide {
        /// Nav width.
        nav_w: f32,
        /// Body width.
        body_w: f32,
        /// Gap between them.
        gap: f32,
        /// Page padding top.
        pad_top: f32,
        /// Page padding left and right.
        pad_x: f32,
        /// Nav padding right (before its border).
        nav_pad_right: f32,
        /// Body padding right and bottom.
        body_pad: (f32, f32),
        /// Gap between sections in the body.
        section_gap: f32,
        /// Padding inside a section.
        section_pad: f32,
    },
    /// One column: a 48px tab row, then the body.
    Narrow {
        /// Tab row height.
        nav_h: f32,
        /// Page padding top.
        pad_top: f32,
        /// Page padding left and right.
        pad_x: f32,
        /// Row gap between tabs and body.
        row_gap: f32,
        /// Gap between sections in the body.
        section_gap: f32,
        /// Padding inside a section.
        section_pad: f32,
    },
}

/// The settings shell for a window `width` px wide.
pub fn settings_layout(width: f32) -> SettingsLayout {
    if width <= NARROW_MAX {
        SettingsLayout::Narrow {
            nav_h: 48.0,
            pad_top: 12.0,
            pad_x: 16.0,
            row_gap: 16.0,
            section_gap: 32.0,
            section_pad: 20.0,
        }
    } else {
        SettingsLayout::Wide {
            nav_w: 200.0,
            body_w: 720.0,
            gap: 44.0,
            pad_top: 32.0,
            pad_x: 24.0,
            nav_pad_right: 22.0,
            body_pad: (12.0, 40.0),
            section_gap: 32.0,
            section_pad: 28.0,
        }
    }
}

/// Height of the topbar above the settings page (fixed, density-independent).
pub const TOPBAR_H: f32 = 58.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_shell_is_fixed_px_200_720() {
        let SettingsLayout::Wide {
            nav_w, body_w, gap, ..
        } = settings_layout(1200.0)
        else {
            panic!("expected the wide layout");
        };
        assert_eq!((nav_w, body_w, gap), (200.0, 720.0, 44.0));
    }

    #[test]
    fn shell_does_not_depend_on_window_width_above_the_breakpoint() {
        assert_eq!(settings_layout(761.0), settings_layout(2400.0));
        assert!(
            matches!(settings_layout(760.0), SettingsLayout::Narrow { nav_h, .. } if nav_h == 48.0)
        );
    }

    #[test]
    fn all_geometry_is_whole_px() {
        let SettingsLayout::Wide {
            nav_w,
            body_w,
            gap,
            pad_top,
            pad_x,
            nav_pad_right,
            body_pad,
            section_gap,
            section_pad,
        } = settings_layout(1000.0)
        else {
            panic!("expected the wide layout");
        };
        for v in [
            nav_w,
            body_w,
            gap,
            pad_top,
            pad_x,
            nav_pad_right,
            body_pad.0,
            body_pad.1,
            section_gap,
            section_pad,
            TOPBAR_H,
        ] {
            assert_eq!(v.fract(), 0.0);
        }
    }
}
