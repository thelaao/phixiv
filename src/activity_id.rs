pub const DEFAULT_LANGUAGE: &str = "jp";
pub const LANGUAGES: [&str; 5] = ["jp", "en", "zh", "zh_tw", "ko"];

#[derive(Debug, Clone, Copy)]
pub struct ActivityId {
    pub offset_end: u8,
    pub tl: bool,
    pub language_id: u8,
    pub illust_id: u32,
    pub index: u16,
}

impl ActivityId {
    pub fn decode(value: u64) -> Self {
        Self {
            offset_end: ((value >> 56) & 0xFF) as u8,
            tl: ((value >> 55) & 1) != 0,
            language_id: ((value >> 48) & 0x7F) as u8,
            illust_id: ((value >> 16) & 0xFFFF_FFFF) as u32,
            index: (value & 0xFFFF) as u16,
        }
    }

    /// Encode using the ActivityId bit layout. Unknown language names encode as
    /// language id 0 (jp).
    pub fn encode(language: &str, illust_id: u32, index: u16, offset_end: u8, tl: bool) -> u64 {
        let language_id = language_id(language);
        (((offset_end & 0xFF) as u64) << 56)
            | ((tl as u64) << 55)
            | (((language_id & 0x7F) as u64) << 48)
            | (((illust_id as u64) & 0xFFFF_FFFF) << 16)
            | ((index as u64) & 0xFFFF)
    }

    pub fn language(&self) -> &'static str {
        LANGUAGES
            .get(self.language_id as usize)
            .copied()
            .unwrap_or(DEFAULT_LANGUAGE)
    }
}

pub fn language_id(language: &str) -> u8 {
    LANGUAGES
        .iter()
        .position(|&candidate| candidate == language)
        .unwrap_or(0) as u8
}

/// Normalize user-provided languages to the supported set, falling back to
/// Japanese for unknown values.
pub fn normalize_language(language: &str) -> &'static str {
    LANGUAGES
        .get(language_id(language) as usize)
        .copied()
        .unwrap_or(DEFAULT_LANGUAGE)
}
