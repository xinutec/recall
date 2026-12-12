//! What a shown line says about itself: who wrote its words, how much
//! processing it has had, and why it is hidden.

/// The model a person's words are recorded under.
pub const HUMAN_MODEL: &str = "human";

/// The live feed's model, as the runner sends it.
pub const LIVE_MODEL: &str = "live";

/// Why a line is hidden: `rendered_lines.hidden_reason`, which only the view
/// writes, one per reason render leaves model text out. Stored and sent to the
/// app as its phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HiddenReason {
    NoWords,
    SilencePhrase,
    RepetitionLoop,
    /// A person's words replaced these.
    Replaced,
    /// A person marked the words as invented.
    NobodySpoke,
    CannotBeMadeOut,
    /// A stretch a person excluded in the app, as if recording had paused.
    Excluded,
    /// An exclusion recovered from the old tables: nobody chose it here, so
    /// the app offers no undo.
    LeftOut,
}

impl HiddenReason {
    pub const ALL: [Self; 8] = [
        Self::NoWords,
        Self::SilencePhrase,
        Self::RepetitionLoop,
        Self::Replaced,
        Self::NobodySpoke,
        Self::CannotBeMadeOut,
        Self::Excluded,
        Self::LeftOut,
    ];

    /// The stored phrase.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoWords => "no words",
            Self::SilencePhrase => "a phrase written over silence",
            Self::RepetitionLoop => "a repetition loop",
            Self::Replaced => "replaced by a person's words",
            Self::NobodySpoke => "nobody spoke",
            Self::CannotBeMadeOut => "cannot be made out",
            Self::Excluded => "excluded",
            Self::LeftOut => "left out",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == stored)
    }
}

impl rusqlite::types::ToSql for HiddenReason {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl rusqlite::types::FromSql for HiddenReason {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        let stored = value.as_str()?;
        Self::parse(stored).ok_or_else(|| {
            rusqlite::types::FromSqlError::Other(format!("no hidden reason {stored:?}").into())
        })
    }
}

/// A row id of its own type: one kind in another's place acts on the wrong
/// row. Read and bound as its column; made from a number with `from_stored`,
/// shed with `stored`; a plain number on the wire.
macro_rules! stored_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash,
            serde::Serialize, serde::Deserialize, ts_rs::TS,
        )]
        #[ts(type = "number")]
        pub struct $name(i64);

        impl $name {
            pub const fn from_stored(id: i64) -> Self {
                Self(id)
            }

            pub const fn stored(self) -> i64 {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }

        impl rusqlite::types::ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
                self.0.to_sql()
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(
                value: rusqlite::types::ValueRef<'_>,
            ) -> rusqlite::types::FromSqlResult<Self> {
                i64::column_result(value).map(Self)
            }
        }
    };
}
pub(crate) use stored_id;

stored_id!(
    /// A shown line's id (`rendered_lines.id`), what the app sends back to act
    /// on a line. Not a [`transcript::EditId`], which names a person's act: the
    /// two are both integers and one in the other's place acts on the wrong row.
    LineId
);

stored_id!(
    /// A provisional turn from the live feed (`live_lines.id`), which a live
    /// line shows until a transcription covers it.
    LiveLineId
);

stored_id!(
    /// A meaning-plane audio row (`audio_segments.id`): not a
    /// [`transcript::ClipId`], which names the ingest store's file.
    AudioSegmentId
);

/// One word of a model line, timed: `rendered_lines.word_timings` holds a
/// JSON array of them, each stored as `[start_us, end_us, text]`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "(i64, i64, String)", into = "(i64, i64, String)")]
pub struct WordTiming {
    pub start_us: i64,
    pub end_us: i64,
    pub text: String,
}

impl From<(i64, i64, String)> for WordTiming {
    fn from((start_us, end_us, text): (i64, i64, String)) -> Self {
        Self {
            start_us,
            end_us,
            text,
        }
    }
}

impl From<WordTiming> for (i64, i64, String) {
    fn from(word: WordTiming) -> Self {
        (word.start_us, word.end_us, word.text)
    }
}

/// How much processing a line has had: the tier the app shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, rename = "Tier")]
pub enum Stage {
    Live,
    Transcribed,
    Diarized,
    Corrected,
}

impl Stage {
    /// As the app and `rendered_lines.tier` spell it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Transcribed => "transcribed",
            Self::Diarized => "diarized",
            Self::Corrected => "corrected",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        [
            Self::Live,
            Self::Transcribed,
            Self::Diarized,
            Self::Corrected,
        ]
        .into_iter()
        .find(|s| s.as_str() == stored)
    }
}

/// Which kind of hide a stored `hidden_reason` is, for the app: a person can
/// take back "nobody spoke" from the line, and an excluded stretch from its
/// row; everything else render decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum HiddenKind {
    NobodySpoke,
    Excluded,
    Other,
}

impl From<HiddenReason> for HiddenKind {
    fn from(reason: HiddenReason) -> Self {
        match reason {
            HiddenReason::NobodySpoke => Self::NobodySpoke,
            HiddenReason::Excluded => Self::Excluded,
            _ => Self::Other,
        }
    }
}
