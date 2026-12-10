//! Loads the user's chosen fonts from the installed system fonts.
//!
//! Only the selected time and date fonts are loaded: one face each, at the
//! requested weight, memory-mapped rather than copied. The list of installed
//! family names (for the settings picker) is built only while the settings
//! window needs it.
//!
//! Each clock line uses its own named egui font family (`chronos-time`,
//! `chronos-date`) whose first font is the user's choice, followed by egui's
//! built-in fonts as a fallback. Those names are registered at startup and
//! always exist, so they are safe to use in every frame even while a font
//! change is pending.

use std::fmt;
use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontTweak};
use eframe::epaint::text::VariationCoords;
use fontique::{Collection, CollectionOptions, FontStyle, FontWeight, FontWidth};

use chronos::settings::TypographySettings;

const TIME_FAMILY: &str = "chronos-time";
const DATE_FAMILY: &str = "chronos-date";

/// A font family name plus a CSS-style weight (100–900).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontRequest {
    pub family: String,
    pub weight: u16,
}

impl FontRequest {
    fn time(typography: &TypographySettings) -> Self {
        Self {
            family: typography.time_font.clone(),
            weight: typography.time_weight,
        }
    }

    fn date(typography: &TypographySettings) -> Self {
        Self {
            family: typography.date_font.clone(),
            weight: typography.date_weight,
        }
    }

    /// Key under which the loaded face is stored in egui's font data, so the
    /// time and date share one face when they ask for the same font.
    fn data_key(&self) -> String {
        format!("{}@{}", self.family, self.weight)
    }
}

/// What was actually loaded for a request, shown in the settings window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontStatus {
    /// Nothing loaded yet.
    Pending,
    /// The requested family is in use. `weight` is the weight actually drawn:
    /// exact for variable fonts, otherwise the nearest installed face.
    Loaded { weight: u16, variable: bool },
    /// The built-in font is used instead.
    Fallback(FontLoadError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontLoadError {
    NotInstalled,
    NoMatchingFace,
    Unreadable,
}

impl fmt::Display for FontLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotInstalled => "font is not installed",
            Self::NoMatchingFace => "font has no usable face",
            Self::Unreadable => "font file could not be read",
        })
    }
}

pub struct FontManager {
    collection: Collection,
    /// Requests currently installed in egui, to skip redundant reloads.
    applied: Option<(FontRequest, FontRequest)>,
    time_status: FontStatus,
    date_status: FontStatus,
    /// Installed family names, sorted. Only kept while the settings window is open.
    family_names: Option<Vec<String>>,
    time_family: FontFamily,
    date_family: FontFamily,
}

impl FontManager {
    pub fn new() -> Self {
        Self {
            collection: Collection::new(CollectionOptions {
                shared: false,
                system_fonts: true,
            }),
            applied: None,
            time_status: FontStatus::Pending,
            date_status: FontStatus::Pending,
            family_names: None,
            time_family: FontFamily::Name(TIME_FAMILY.into()),
            date_family: FontFamily::Name(DATE_FAMILY.into()),
        }
    }

    pub fn time_family(&self) -> &FontFamily {
        &self.time_family
    }

    pub fn date_family(&self) -> &FontFamily {
        &self.date_family
    }

    pub fn time_status(&self) -> &FontStatus {
        &self.time_status
    }

    pub fn date_status(&self) -> &FontStatus {
        &self.date_status
    }

    /// Loads the fonts in `typography` into egui if they differ from what is
    /// installed. Missing or unreadable fonts fall back to the built-in font.
    /// The change takes effect from egui's next pass.
    pub fn apply(&mut self, ctx: &egui::Context, typography: &TypographySettings) {
        let time = FontRequest::time(typography);
        let date = FontRequest::date(typography);
        if self
            .applied
            .as_ref()
            .is_some_and(|(t, d)| *t == time && *d == date)
        {
            return;
        }

        let mut definitions = FontDefinitions::default();
        let builtin = definitions
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();

        self.time_status = self.install(&mut definitions, &time, TIME_FAMILY, &builtin);
        self.date_status = self.install(&mut definitions, &date, DATE_FAMILY, &builtin);

        ctx.set_fonts(definitions);
        self.applied = Some((time, date));
    }

    /// Loads `request` and registers `family_name` as it, followed by egui's
    /// built-in fonts for any characters it lacks.
    fn install(
        &mut self,
        definitions: &mut FontDefinitions,
        request: &FontRequest,
        family_name: &str,
        builtin: &[String],
    ) -> FontStatus {
        let mut chain = Vec::with_capacity(builtin.len() + 1);
        let status = match self.load(request) {
            Ok((data, status)) => {
                let key = request.data_key();
                definitions
                    .font_data
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(data));
                chain.push(key);
                status
            }
            Err(error) => {
                log::warn!(
                    "font {:?} (weight {}): {error}; using the built-in font",
                    request.family,
                    request.weight
                );
                FontStatus::Fallback(error)
            }
        };
        chain.extend(builtin.iter().cloned());
        definitions
            .families
            .insert(FontFamily::Name(family_name.into()), chain);
        status
    }

    fn load(&mut self, request: &FontRequest) -> Result<(FontData, FontStatus), FontLoadError> {
        let family = self
            .collection
            .family_by_name(&request.family)
            .ok_or(FontLoadError::NotInstalled)?;
        let font = family
            .match_font(
                FontWidth::NORMAL,
                FontStyle::Normal,
                FontWeight::new(f32::from(request.weight)),
                false,
            )
            .ok_or(FontLoadError::NoMatchingFace)?;
        let blob = font.load(None).ok_or(FontLoadError::Unreadable)?;

        let mut tweak = FontTweak::default();
        let variable = font.has_weight_axis();
        let weight = if variable {
            let wght = weight_axis_value(font, request.weight);
            tweak.coords = VariationCoords::new([(b"wght", wght)]);
            wght.round() as u16
        } else {
            font.weight().value().round() as u16
        };

        log::info!(
            "loaded font {:?} weight {weight}{}",
            request.family,
            if variable { " (variable)" } else { "" }
        );
        let data = FontData::from_blob(Arc::new(blob), font.index()).tweak(tweak);
        Ok((data, FontStatus::Loaded { weight, variable }))
    }

    /// Installed font family names, sorted case-insensitively. Enumerated on
    /// first use and kept until `release_family_names`.
    pub fn family_names(&mut self) -> &[String] {
        self.family_names.get_or_insert_with(|| {
            let mut names: Vec<String> =
                self.collection.family_names().map(str::to_owned).collect();
            names.sort_by_key(|name| name.to_lowercase());
            names.dedup();
            log::debug!("enumerated {} font families", names.len());
            names
        })
    }

    /// Frees the family-name list once the settings window is closed.
    pub fn release_family_names(&mut self) {
        self.family_names = None;
    }
}

/// The requested weight, clamped to the range the font's `wght` axis supports.
fn weight_axis_value(font: &fontique::FontInfo, requested: u16) -> f32 {
    let requested = f32::from(requested);
    font.axes()
        .iter()
        .find(|axis| axis.tag.to_be_bytes() == *b"wght")
        .map_or(requested, |axis| requested.clamp(axis.min, axis.max))
}
