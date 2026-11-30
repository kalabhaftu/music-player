use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsWord {
    pub time_ms: u64,
    #[serde(default)]
    pub end_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LyricsLine {
    pub time_ms: u64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<LyricsWord>,
    #[serde(default)]
    pub end_ms: Option<u64>,
    #[serde(default)]
    pub backing: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub translation: String,
    #[serde(default)]
    pub romanization: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LyricsDocument {
    pub lines: Vec<LyricsLine>,
    pub offset_ms: i64,
    pub metadata: HashMap<String, String>,
}

impl LyricsDocument {
    pub fn new(lines: Vec<LyricsLine>, offset_ms: i64) -> Self {
        Self {
            lines,
            offset_ms,
            metadata: HashMap::new(),
        }
    }

    pub fn adjusted_position(&self, position_ms: u64) -> u64 {
        if self.offset_ms < 0 {
            position_ms.saturating_add(self.offset_ms.unsigned_abs())
        } else {
            position_ms.saturating_sub(self.offset_ms as u64)
        }
    }

    pub fn at(&self, position_ms: u64) -> &str {
        self.active_index(position_ms)
            .map_or("", |index| self.lines[index].text.as_str())
    }

    pub fn active_index(&self, position_ms: u64) -> Option<usize> {
        if self.offset_ms > 0 && position_ms < self.offset_ms as u64 {
            return None;
        }
        let adjusted = self.adjusted_position(position_ms);
        self.lines
            .partition_point(|line| line.time_ms <= adjusted)
            .checked_sub(1)
    }

    /// Whether at least one line carries per-word or per-syllable timestamps.
    pub fn has_word_timing(&self) -> bool {
        self.lines.iter().any(|line| !line.words.is_empty())
    }
}
