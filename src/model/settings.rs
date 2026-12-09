use rusqlite::Connection;
use uuid::Uuid;

use super::JobId;
use crate::appearance::{Appearance, Motion, Palette, Palettes, TextSize};
use crate::database::schema::{self, device_settings, settings};
use crate::database::{Error, Write};

/// The settings every device shares, from `settings`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub appearance: Appearance,
    pub motion: Motion,
    pub palettes: Palettes,
}

impl Settings {
    pub fn read(connection: &Connection) -> Result<Self, Error> {
        Ok(connection.query_row(
            "SELECT appearance, motion, light_palette, dark_palette FROM settings",
            [],
            |row| {
                Ok(Self {
                    appearance: row.get(0)?,
                    motion: row.get(1)?,
                    palettes: Palettes {
                        light: row.get(2)?,
                        dark: row.get(3)?,
                    },
                })
            },
        )?)
    }
}

/// This device's own, from `device_settings` in device.sqlite: never synced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceSettings {
    /// As the window was last left; `None`: never, so it opens at the default.
    pub window: Option<SavedWindow>,
    pub sidebar_collapsed: bool,
    pub last_page: LastPage,
    pub text_size: TextSize,
    /// Whether to ask, on start, if there's a newer release.
    pub check_for_updates: bool,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            window: None,
            sidebar_collapsed: false,
            last_page: LastPage::default(),
            text_size: TextSize::default(),
            check_for_updates: true,
        }
    }
}

impl DeviceSettings {
    pub fn read(device: &Connection) -> Result<Self, Error> {
        type Row = (
            Option<WindowState>,
            Option<i32>,
            Option<i32>,
            Option<u32>,
            Option<u32>,
            bool,
            String,
            Option<Uuid>,
            u32,
            bool,
        );
        let (
            state,
            x,
            y,
            width,
            height,
            sidebar_collapsed,
            last_page,
            last_job,
            text_size,
            check_for_updates,
        ): Row = device.query_row(
            "SELECT window_state, window_x, window_y, window_width, window_height,
                        sidebar_collapsed, last_page, last_job, text_scale, check_for_updates
                 FROM device_settings",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                ))
            },
        )?;
        let window = match (state, x, y, width, height) {
            (Some(state), Some(x), Some(y), Some(width), Some(height)) => Some(SavedWindow {
                state,
                x,
                y,
                width,
                height,
            }),
            _ => None,
        };
        let last_page = match (last_page.as_str(), last_job) {
            ("job", Some(job)) => LastPage::Job(JobId(job)),
            ("facts", _) => LastPage::Facts,
            _ => LastPage::Resumes,
        };
        Ok(Self {
            window,
            sidebar_collapsed,
            last_page,
            text_size: TextSize::new(text_size as f32),
            check_for_updates,
        })
    }
}

/// Where the window was and how, in logical pixels. For a maximized or full
/// screen window, the bounds it restores to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedWindow {
    pub state: WindowState,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Windowed,
    Maximized,
    Fullscreen,
}

/// The page to open on start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LastPage {
    #[default]
    Resumes,
    Job(JobId),
    Facts,
}

pub fn set_appearance(write: &mut Write, appearance: Appearance) -> Result<(), Error> {
    write.set(settings::APPEARANCE, 1, &appearance.stored())
}

pub fn set_motion(write: &mut Write, motion: Motion) -> Result<(), Error> {
    write.set(settings::MOTION, 1, &motion.stored())
}

pub fn set_palette(write: &mut Write, palette: Palette) -> Result<(), Error> {
    let column = if palette.is_dark() {
        settings::DARK_PALETTE
    } else {
        settings::LIGHT_PALETTE
    };
    write.set(column, 1, &palette.stored())
}

/// Whether the user knows a résumé's lines open the facts they came from.
pub fn resume_lines_explained(connection: &Connection) -> Result<bool, Error> {
    Ok(
        connection.query_row("SELECT resume_lines_explained FROM settings", [], |row| {
            row.get(0)
        })?,
    )
}

/// Records that the user knows.
pub fn set_resume_lines_explained(write: &mut Write) -> Result<(), Error> {
    write.set(settings::RESUME_LINES_EXPLAINED, 1, &true)
}

/// Whether the user has been told what career facts are.
pub fn facts_explained(connection: &Connection) -> Result<bool, Error> {
    Ok(connection.query_row("SELECT facts_explained FROM settings", [], |row| row.get(0))?)
}

/// Records that the user has been told.
pub fn set_facts_explained(write: &mut Write) -> Result<(), Error> {
    write.set(settings::FACTS_EXPLAINED, 1, &true)
}

/// Shows the notes that explain a page again: how to read a résumé, and what
/// career facts are.
pub fn show_tips_again(write: &mut Write) -> Result<(), Error> {
    write.set(settings::RESUME_LINES_EXPLAINED, 1, &false)?;
    write.set(settings::FACTS_EXPLAINED, 1, &false)
}

/// The made-up name sent to models in place of the user's.
pub fn stand_in_name(connection: &Connection) -> Result<String, Error> {
    Ok(connection.query_row("SELECT stand_in_name FROM settings", [], |row| row.get(0))?)
}

/// Why a stand-in name wasn't saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Empty,
    /// Already in the user's facts, so putting their name back where a model
    /// wrote it would also change that.
    InFacts,
}

/// Saves `name` as the stand-in, or says why not.
pub fn set_stand_in_name(write: &mut Write, name: &str) -> Result<Option<Refused>, Error> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(Some(Refused::Empty));
    }
    let in_facts: bool = write
        .prepare(
            "SELECT EXISTS (SELECT 1 FROM facts
                            WHERE deleted_at IS NULL AND instr(lower(text), lower(?1)) > 0)",
        )?
        .query_row([name], |row| row.get(0))?;
    if in_facts {
        return Ok(Some(Refused::InFacts));
    }
    write.set(settings::STAND_IN_NAME, 1, &name)?;
    Ok(None)
}

pub fn set_sidebar_collapsed(write: &mut Write, collapsed: bool) -> Result<(), Error> {
    write.set(device_settings::SIDEBAR_COLLAPSED, 1, &collapsed)
}

pub fn set_check_for_updates(write: &mut Write, check: bool) -> Result<(), Error> {
    write.set(device_settings::CHECK_FOR_UPDATES, 1, &check)
}

pub fn set_text_size(write: &mut Write, size: TextSize) -> Result<(), Error> {
    write.set(device_settings::TEXT_SCALE, 1, &size.percent())
}

pub fn set_last_page(write: &mut Write, page: LastPage) -> Result<(), Error> {
    let (name, job) = match page {
        LastPage::Resumes => ("resumes", None),
        LastPage::Job(job) => ("job", Some(job.0)),
        LastPage::Facts => ("facts", None),
    };
    write.update(
        schema::DeviceSettings,
        1,
        &[
            device_settings::LAST_PAGE.value(&name),
            device_settings::LAST_JOB.value(&job),
        ],
    )
}

pub fn save_window(write: &mut Write, window: SavedWindow) -> Result<(), Error> {
    write.update(
        schema::DeviceSettings,
        1,
        &[
            device_settings::WINDOW_STATE.value(&Some(window.state.stored())),
            device_settings::WINDOW_X.value(&Some(window.x)),
            device_settings::WINDOW_Y.value(&Some(window.y)),
            device_settings::WINDOW_WIDTH.value(&Some(window.width)),
            device_settings::WINDOW_HEIGHT.value(&Some(window.height)),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Writer;
    use crate::model::commands;

    #[test]
    fn settings_start_at_their_defaults() -> Result<(), Error> {
        let writer = Writer::open_in_memory()?;
        assert_eq!(Settings::read(writer.kron())?, Settings::default());
        assert_eq!(
            DeviceSettings::read(writer.device())?,
            DeviceSettings::default()
        );
        Ok(())
    }

    #[test]
    fn settings_read_back_as_set() -> Result<(), Error> {
        let mut writer = Writer::open_in_memory()?;
        let job = JobId::new();
        let window = SavedWindow {
            state: WindowState::Maximized,
            x: -20,
            y: 40,
            width: 1280,
            height: 800,
        };
        writer.execute(|write| {
            set_appearance(write, Appearance::Dark)?;
            set_motion(write, Motion::Reduced)?;
            set_sidebar_collapsed(write, true)?;
            set_last_page(write, LastPage::Job(job))?;
            set_text_size(write, TextSize::new(125.))?;
            set_check_for_updates(write, false)?;
            save_window(write, window)
        })?;
        assert_eq!(
            Settings::read(writer.kron())?,
            Settings {
                appearance: Appearance::Dark,
                motion: Motion::Reduced,
                palettes: Palettes::default(),
            }
        );
        assert_eq!(
            DeviceSettings::read(writer.device())?,
            DeviceSettings {
                window: Some(window),
                sidebar_collapsed: true,
                last_page: LastPage::Job(job),
                text_size: TextSize::new(125.),
                check_for_updates: false,
            }
        );

        // Leaving the job page forgets the job, as the schema's CHECK asks.
        writer.execute(|write| set_last_page(write, LastPage::Facts))?;
        assert_eq!(
            DeviceSettings::read(writer.device())?.last_page,
            LastPage::Facts
        );
        Ok(())
    }

    /// The schema lists the palettes it accepts; one missing there can't be saved.
    #[test]
    fn every_palette_can_be_saved_without_changing_the_other_mode() -> Result<(), Error> {
        let mut writer = Writer::open_in_memory()?;
        for palette in Palette::ALL {
            let before = Settings::read(writer.kron())?;
            writer.execute(|write| set_palette(write, palette))?;
            let after = Settings::read(writer.kron())?;
            assert_eq!(after.palettes.for_mode(palette.is_dark()), palette);
            assert_eq!(
                after.palettes.for_mode(!palette.is_dark()),
                before.palettes.for_mode(!palette.is_dark()),
                "{palette:?}"
            );
            assert_eq!(after.appearance, before.appearance);
        }
        let palettes = Settings::read(writer.kron())?.palettes;
        writer.execute(|write| set_appearance(write, Appearance::Dark))?;
        assert_eq!(Settings::read(writer.kron())?.palettes, palettes);
        Ok(())
    }

    #[test]
    fn a_stand_in_name_in_the_facts_or_empty_is_refused() -> Result<(), Error> {
        let mut writer = Writer::open_in_memory()?;
        assert_eq!(stand_in_name(writer.kron())?, "Jordan Ellis");
        writer.execute(|write| commands::add_note(write, "Mentored Sam Okafor, a new hire."))?;
        for (name, refused) in [
            ("  ", Some(Refused::Empty)),
            ("sam okafor", Some(Refused::InFacts)),
            (" Riley Novak ", None),
        ] {
            let (saved, _) = writer.execute(|write| set_stand_in_name(write, name))?;
            assert_eq!(saved, refused, "{name:?}");
        }
        assert_eq!(stand_in_name(writer.kron())?, "Riley Novak");
        Ok(())
    }
}
