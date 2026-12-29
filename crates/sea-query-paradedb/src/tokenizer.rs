//! ParadeDB tokenizers, token filters, and per-field index options.
//!
//! Supports all 13 `pg_search` 0.28.4+ tokenizers:
//! `unicode_words`, `simple`, `icu`, `chinese_compatible`, `jieba`, `lindera`,
//! `literal`, `literal_normalized`, `ngram`, `edge_ngram`, `regex_pattern`,
//! `source_code`, and `whitespace`.
//!
//! ```
//! use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};
//!
//! let tokenizer = Tokenizer::simple(SimpleOptions::default().stemmer("english"));
//! let sql = tokenizer.to_sql_cast().unwrap();
//! assert!(sql.contains("pdb.simple"));
//! assert!(sql.contains("english"));
//! ```

use crate::error::ValidationError;

/// SQL type name for tokenizer field alias casts (`pdb.alias`).
pub const PDB_TYPE_TOKENIZER_ALIAS: &str = "pdb.alias";
/// SQL type name for the `chinese_compatible` tokenizer.
pub const PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE: &str = "pdb.chinese_compatible";
/// SQL type name for the `jieba` tokenizer.
pub const PDB_TYPE_TOKENIZER_JIEBA: &str = "pdb.jieba";
/// SQL type name for the `lindera` tokenizer.
pub const PDB_TYPE_TOKENIZER_LINDERA: &str = "pdb.lindera";
/// SQL type name for the `literal` tokenizer.
pub const PDB_TYPE_TOKENIZER_LITERAL: &str = "pdb.literal";
/// SQL type name for the `literal_normalized` tokenizer.
pub const PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED: &str = "pdb.literal_normalized";
/// SQL type name for the `ngram` tokenizer.
pub const PDB_TYPE_TOKENIZER_NGRAM: &str = "pdb.ngram";
/// SQL type name for the `regex_pattern` tokenizer.
pub const PDB_TYPE_TOKENIZER_REGEX: &str = "pdb.regex_pattern";
/// SQL type name for the `simple` tokenizer.
pub const PDB_TYPE_TOKENIZER_SIMPLE: &str = "pdb.simple";
/// SQL type name for the `source_code` tokenizer.
pub const PDB_TYPE_TOKENIZER_SOURCE_CODE: &str = "pdb.source_code";
/// SQL type name for the `unicode_words` tokenizer.
pub const PDB_TYPE_TOKENIZER_UNICODE_WORDS: &str = "pdb.unicode_words";
/// SQL type name for the `whitespace` tokenizer.
pub const PDB_TYPE_TOKENIZER_WHITESPACE: &str = "pdb.whitespace";
/// SQL type name for the `icu` tokenizer.
pub const PDB_TYPE_TOKENIZER_ICU: &str = "pdb.icu";
/// SQL type name for the `edge_ngram` tokenizer.
pub const PDB_TYPE_TOKENIZER_EDGE_NGRAM: &str = "pdb.edge_ngram";

const STEMMER_LANGUAGES: &[&str] = &[
    "arabic",
    "czech",
    "danish",
    "dutch",
    "english",
    "finnish",
    "french",
    "german",
    "greek",
    "hungarian",
    "italian",
    "norwegian",
    "polish",
    "portuguese",
    "romanian",
    "russian",
    "spanish",
    "swedish",
    "tamil",
    "turkish",
];

const STOPWORD_LANGUAGES: &[&str] = &[
    "czech",
    "danish",
    "dutch",
    "english",
    "finnish",
    "french",
    "german",
    "hungarian",
    "italian",
    "norwegian",
    "polish",
    "portuguese",
    "russian",
    "spanish",
    "swedish",
];

/// How tokenizer arguments are rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArgStyle {
    /// SQL cast arguments are single-quoted (`'stemmer=english'`).
    SqlCast,
    /// `search_tokenizer` arguments are unquoted (`stemmer=english`).
    SearchTokenizer,
}

/// Posting-list recording level for a text field (`record=...`).
///
/// ParadeDB defaults to `position` for most tokenizers and `basic` for
/// `literal` / `literal_normalized`. Setting `freq` or `basic` disables
/// phrase and proximity queries on the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordOption {
    /// Store document IDs, term frequencies, and token positions.
    Position,
    /// Store document IDs and term frequencies (no positions).
    Freq,
    /// Store document IDs only (no frequencies or positions).
    Basic,
}

impl RecordOption {
    /// Returns the ParadeDB SQL keyword for this recording level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Position => "position",
            Self::Freq => "freq",
            Self::Basic => "basic",
        }
    }
}

/// Dictionary language for the `pdb.lindera(...)` CJK tokenizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinderaLanguage {
    /// Chinese dictionary (`pdb.lindera(chinese)`).
    Chinese,
    /// Korean dictionary (`pdb.lindera(korean)`).
    Korean,
    /// Japanese dictionary (`pdb.lindera(japanese)`).
    Japanese,
}

impl LinderaLanguage {
    /// Returns the ParadeDB SQL dictionary identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chinese => "chinese",
            Self::Korean => "korean",
            Self::Japanese => "japanese",
        }
    }
}

/// Character classes accepted by `pdb.edge_ngram` via `token_chars=...`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenChar {
    /// Alphabetic characters (`letter`).
    Letter,
    /// Numeric digits (`digit`).
    Digit,
    /// Whitespace characters (`whitespace`).
    Whitespace,
    /// Punctuation characters (`punctuation`).
    Punctuation,
    /// Symbol characters (`symbol`).
    Symbol,
}

impl TokenChar {
    /// Returns the ParadeDB SQL keyword for this character class.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Letter => "letter",
            Self::Digit => "digit",
            Self::Whitespace => "whitespace",
            Self::Punctuation => "punctuation",
            Self::Symbol => "symbol",
        }
    }
}

/// Traditional/Simplified Chinese conversion applied before tokenization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChineseConvert {
    /// Traditional to Simplified (`t2s`).
    T2s,
    /// Simplified to Traditional (`s2t`).
    S2t,
    /// Traditional Taiwan to Simplified (`tw2s`).
    Tw2s,
    /// Traditional Taiwan to Simplified, with idioms (`tw2sp`).
    Tw2sp,
    /// Simplified to Traditional Taiwan (`s2tw`).
    S2tw,
    /// Simplified to Traditional Taiwan, with idioms (`s2twp`).
    S2twp,
}

impl ChineseConvert {
    /// Returns the ParadeDB SQL keyword for this conversion mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::T2s => "t2s",
            Self::S2t => "s2t",
            Self::Tw2s => "tw2s",
            Self::Tw2sp => "tw2sp",
            Self::S2tw => "s2tw",
            Self::S2twp => "s2twp",
        }
    }

    /// Returns the `pdb.match` JSON keyword for this conversion mode.
    ///
    /// ParadeDB's JSON tokenizer parser expects the Rust variant names (`T2S`, `S2T`, ...).
    #[must_use]
    pub const fn as_match_json_str(self) -> &'static str {
        match self {
            Self::T2s => "T2S",
            Self::S2t => "S2T",
            Self::Tw2s => "TW2S",
            Self::Tw2sp => "TW2SP",
            Self::S2tw => "S2TW",
            Self::S2twp => "S2TWP",
        }
    }
}

/// Per-field ParadeDB index options shared across all tokenizers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FieldOptions {
    /// BM25 term-frequency saturation parameter `k1` in `0.0..=100.0` (default `1.2`).
    pub k1: Option<f64>,
    /// BM25 length-normalization parameter `b` in `0.0..=1.0` (default `0.75`).
    pub b: Option<f64>,
    /// Store precise field-length norms (`pnorms=true|false`, default `false`).
    pub pnorms: Option<bool>,
    /// Enable bitmap postings (`bitmap_postings=true|false`, default `true`).
    pub bitmap_postings: Option<bool>,
    /// Posting-list recording level (`record=position|freq|basic`).
    pub record: Option<RecordOption>,
    /// Enable columnar storage for joins, facets, and aggregates (`columnar=true|false`).
    pub columnar: Option<bool>,
    /// Field alias for multiple tokenizers on one column or expression (`alias=...`).
    pub alias: Option<String>,
    /// Expand dotted JSON keys into nested objects (`expand_dots=true|false`).
    pub expand_dots: Option<bool>,
}

impl FieldOptions {
    /// Returns `true` if no per-field index option is configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.k1.is_none()
            && self.b.is_none()
            && self.pnorms.is_none()
            && self.bitmap_postings.is_none()
            && self.record.is_none()
            && self.columnar.is_none()
            && self.alias.is_none()
            && self.expand_dots.is_none()
    }

    /// Validates all configured field options.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(k1) = self.k1
            && (!k1.is_finite() || !(0.0..=100.0).contains(&k1))
        {
            return Err(ValidationError::InvalidK1(k1));
        }
        if let Some(b) = self.b
            && (!b.is_finite() || !(0.0..=1.0).contains(&b))
        {
            return Err(ValidationError::InvalidB(b));
        }
        if let Some(ref alias) = self.alias {
            validate_alias(alias)?;
        }
        Ok(())
    }

    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        self.validate()?;
        if let Some(k1) = self.k1 {
            args.push(render_option_arg(style, &format!("k1={}", format_f64(k1))));
        }
        if let Some(b) = self.b {
            args.push(render_option_arg(style, &format!("b={}", format_f64(b))));
        }
        if let Some(pnorms) = self.pnorms {
            args.push(render_option_arg(style, &format!("pnorms={pnorms}")));
        }
        if let Some(bitmap_postings) = self.bitmap_postings {
            args.push(render_option_arg(
                style,
                &format!("bitmap_postings={bitmap_postings}"),
            ));
        }
        if let Some(record) = self.record {
            args.push(render_option_arg(
                style,
                &format!("record={}", record.as_str()),
            ));
        }
        if let Some(columnar) = self.columnar {
            args.push(render_option_arg(style, &format!("columnar={columnar}")));
        }
        if let Some(ref alias) = self.alias {
            args.push(render_option_arg(style, &format!("alias={alias}")));
        }
        if let Some(expand_dots) = self.expand_dots {
            args.push(render_option_arg(
                style,
                &format!("expand_dots={expand_dots}"),
            ));
        }
        Ok(())
    }
}

/// Token filters supported on every ParadeDB tokenizer except `literal`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenFilters {
    /// Lowercase tokens (`lowercase=true|false`).
    pub lowercase: Option<bool>,
    /// Stemmer language name (`stemmer=<language>`, e.g. `"english"`).
    pub stemmer: Option<String>,
    /// Fold non-ASCII characters to ASCII (`ascii_folding=true|false`).
    pub ascii_folding: Option<bool>,
    /// Stopword language(s) (`stopwords_language=...`, e.g. `["english"]`).
    pub stopwords: Option<Vec<String>>,
    /// Keep only alphanumeric tokens (`alpha_num_only=true|false`).
    pub alphanumeric_only: Option<bool>,
    /// Drop tokens shorter than this length (`remove_short=<n>`).
    pub remove_short: Option<usize>,
    /// Drop tokens longer than this length (`remove_long=<n>`).
    pub remove_long: Option<usize>,
    /// Trim leading and trailing whitespace (`trim=true|false`).
    pub trim: Option<bool>,
}

impl TokenFilters {
    /// Returns `true` if no token filter is configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lowercase.is_none()
            && self.stemmer.is_none()
            && self.ascii_folding.is_none()
            && self.stopwords.is_none()
            && self.alphanumeric_only.is_none()
            && self.remove_short.is_none()
            && self.remove_long.is_none()
            && self.trim.is_none()
    }

    /// Validates all configured token filters.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(ref lang) = self.stemmer {
            validate_stemmer_language(lang)?;
        }
        if let Some(ref langs) = self.stopwords {
            if langs.is_empty() {
                return Err(ValidationError::InvalidOptionValue {
                    option: "stopwords_language",
                    value: String::new(),
                    reason: "must specify at least one language",
                });
            }
            for lang in langs {
                validate_stopword_language(lang)?;
            }
        }
        if let Some(0) = self.remove_short {
            return Err(ValidationError::InvalidTokenLength {
                remove_short: self.remove_short,
                remove_long: self.remove_long,
            });
        }
        if let Some(0) = self.remove_long {
            return Err(ValidationError::InvalidTokenLength {
                remove_short: self.remove_short,
                remove_long: self.remove_long,
            });
        }
        if let (Some(short), Some(long)) = (self.remove_short, self.remove_long)
            && short > long
        {
            return Err(ValidationError::InvalidTokenLength {
                remove_short: Some(short),
                remove_long: Some(long),
            });
        }
        Ok(())
    }

    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        self.validate()?;
        if let Some(lowercase) = self.lowercase {
            args.push(render_option_arg(style, &format!("lowercase={lowercase}")));
        }
        if let Some(ref stemmer) = self.stemmer {
            args.push(render_option_arg(
                style,
                &format!("stemmer={}", stemmer.to_ascii_lowercase()),
            ));
        }
        if let Some(ascii_folding) = self.ascii_folding {
            args.push(render_option_arg(
                style,
                &format!("ascii_folding={ascii_folding}"),
            ));
        }
        if let Some(ref stopwords) = self.stopwords {
            let langs = stopwords
                .iter()
                .map(|lang| canonicalize_stopword_language(lang))
                .collect::<Result<Vec<_>, _>>()?
                .join(",");
            args.push(render_option_arg(
                style,
                &format!("stopwords_language={langs}"),
            ));
        }
        if let Some(alpha_num_only) = self.alphanumeric_only {
            args.push(render_option_arg(
                style,
                &format!("alpha_num_only={alpha_num_only}"),
            ));
        }
        if let Some(remove_short) = self.remove_short {
            args.push(render_option_arg(
                style,
                &format!("remove_short={remove_short}"),
            ));
        }
        if let Some(remove_long) = self.remove_long {
            args.push(render_option_arg(
                style,
                &format!("remove_long={remove_long}"),
            ));
        }
        if let Some(trim) = self.trim {
            args.push(render_option_arg(style, &format!("trim={trim}")));
        }
        Ok(())
    }
}

macro_rules! impl_field_option_methods {
    ($ty:ty) => {
        impl $ty {
            /// Sets the BM25 `k1` saturation parameter (`0.0..=100.0`, default `1.2`).
            #[must_use]
            pub fn k1(mut self, k1: f64) -> Self {
                self.field.k1 = Some(k1);
                self
            }

            /// Sets the BM25 `b` length-normalization parameter (`0.0..=1.0`, default `0.75`).
            #[must_use]
            pub fn b(mut self, b: f64) -> Self {
                self.field.b = Some(b);
                self
            }

            /// Enables or disables precise field-length norms (`pnorms`).
            #[must_use]
            pub fn pnorms(mut self, enabled: bool) -> Self {
                self.field.pnorms = Some(enabled);
                self
            }

            /// Enables or disables bitmap postings (`bitmap_postings`).
            #[must_use]
            pub fn bitmap_postings(mut self, enabled: bool) -> Self {
                self.field.bitmap_postings = Some(enabled);
                self
            }

            /// Sets the posting-list recording level (`record=position|freq|basic`).
            #[must_use]
            pub fn record(mut self, record: RecordOption) -> Self {
                self.field.record = Some(record);
                self
            }

            /// Enables or disables columnar storage (`columnar`).
            #[must_use]
            pub fn columnar(mut self, enabled: bool) -> Self {
                self.field.columnar = Some(enabled);
                self
            }

            /// Sets a field alias (`alias=...`) for multiple tokenizers or expressions.
            #[must_use]
            pub fn alias(mut self, alias: impl Into<String>) -> Self {
                self.field.alias = Some(alias.into());
                self
            }

            /// Controls whether dotted JSON keys are expanded (`expand_dots`).
            #[must_use]
            pub fn expand_dots(mut self, enabled: bool) -> Self {
                self.field.expand_dots = Some(enabled);
                self
            }
        }
    };
}

macro_rules! impl_token_filter_methods {
    ($ty:ty) => {
        impl $ty {
            /// Controls the `lowercase` token filter.
            #[must_use]
            pub fn lowercase(mut self, enabled: bool) -> Self {
                self.filters.lowercase = Some(enabled);
                self
            }

            /// Sets the `stemmer` language filter (e.g. `"english"`).
            #[must_use]
            pub fn stemmer(mut self, language: impl Into<String>) -> Self {
                self.filters.stemmer = Some(language.into());
                self
            }

            /// Controls the `ascii_folding` token filter.
            #[must_use]
            pub fn ascii_folding(mut self, enabled: bool) -> Self {
                self.filters.ascii_folding = Some(enabled);
                self
            }

            /// Sets a single stopword language (`stopwords_language=<lang>`).
            #[must_use]
            pub fn stopwords(mut self, language: impl Into<String>) -> Self {
                self.filters.stopwords = Some(vec![language.into()]);
                self
            }

            /// Sets multiple stopword languages (`stopwords_language=<lang1,lang2>`).
            #[must_use]
            pub fn stopwords_languages<I, S>(mut self, languages: I) -> Self
            where
                I: IntoIterator<Item = S>,
                S: Into<String>,
            {
                self.filters.stopwords = Some(languages.into_iter().map(Into::into).collect());
                self
            }

            /// Controls the `alpha_num_only` token filter.
            #[must_use]
            pub fn alphanumeric_only(mut self, enabled: bool) -> Self {
                self.filters.alphanumeric_only = Some(enabled);
                self
            }

            /// Sets minimum and/or maximum token length (`remove_short`, `remove_long`).
            #[must_use]
            pub fn token_length(
                mut self,
                remove_short: Option<usize>,
                remove_long: Option<usize>,
            ) -> Self {
                self.filters.remove_short = remove_short;
                self.filters.remove_long = remove_long;
                self
            }

            /// Drops tokens shorter than `min_len` (`remove_short=<min_len>`).
            #[must_use]
            pub fn remove_short(mut self, min_len: usize) -> Self {
                self.filters.remove_short = Some(min_len);
                self
            }

            /// Drops tokens longer than `max_len` (`remove_long=<max_len>`).
            #[must_use]
            pub fn remove_long(mut self, max_len: usize) -> Self {
                self.filters.remove_long = Some(max_len);
                self
            }

            /// Controls the `trim` whitespace token filter.
            #[must_use]
            pub fn trim(mut self, enabled: bool) -> Self {
                self.filters.trim = Some(enabled);
                self
            }
        }
    };
}

/// Options for standard tokenizers that accept token filters and per-field options.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StandardTokenizerOptions {
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl StandardTokenizerOptions {
    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        self.filters.push_args(args, style)?;
        self.field.push_args(args, style)
    }
}

impl_field_option_methods!(StandardTokenizerOptions);
impl_token_filter_methods!(StandardTokenizerOptions);

/// Options for the `simple` tokenizer.
pub type SimpleOptions = StandardTokenizerOptions;
/// Options for the `icu` tokenizer.
pub type IcuOptions = StandardTokenizerOptions;
/// Options for the `literal_normalized` tokenizer.
pub type LiteralNormalizedOptions = StandardTokenizerOptions;
/// Options for the `source_code` tokenizer.
pub type SourceCodeOptions = StandardTokenizerOptions;
/// Options for the `whitespace` tokenizer.
pub type WhitespaceOptions = StandardTokenizerOptions;
/// Options for the `regex_pattern` tokenizer.
pub type RegexPatternOptions = StandardTokenizerOptions;

/// Options for the `unicode_words` tokenizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UnicodeWordsOptions {
    /// Remove emoji tokens (`remove_emojis=true|false`).
    pub remove_emojis: Option<bool>,
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl UnicodeWordsOptions {
    /// Controls `remove_emojis=true|false`.
    #[must_use]
    pub fn remove_emojis(mut self, enabled: bool) -> Self {
        self.remove_emojis = Some(enabled);
        self
    }

    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        if let Some(remove_emojis) = self.remove_emojis {
            args.push(render_option_arg(
                style,
                &format!("remove_emojis={remove_emojis}"),
            ));
        }
        self.filters.push_args(args, style)?;
        self.field.push_args(args, style)
    }
}

impl_field_option_methods!(UnicodeWordsOptions);
impl_token_filter_methods!(UnicodeWordsOptions);

/// Options for the `chinese_compatible` tokenizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChineseCompatibleOptions {
    /// Convert Traditional and Simplified Chinese before tokenization.
    pub chinese_convert: Option<ChineseConvert>,
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl ChineseCompatibleOptions {
    /// Sets `chinese_convert=<mode>`.
    #[must_use]
    pub fn chinese_convert(mut self, mode: ChineseConvert) -> Self {
        self.chinese_convert = Some(mode);
        self
    }

    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        if let Some(mode) = self.chinese_convert {
            args.push(render_option_arg(
                style,
                &format!("chinese_convert={}", mode.as_str()),
            ));
        }
        self.filters.push_args(args, style)?;
        self.field.push_args(args, style)
    }
}

impl_field_option_methods!(ChineseCompatibleOptions);
impl_token_filter_methods!(ChineseCompatibleOptions);

/// Options for the `literal` tokenizer.
///
/// The `literal` tokenizer preserves source text verbatim and rejects token filters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiteralOptions {
    /// Per-field index options.
    pub field: FieldOptions,
}

impl_field_option_methods!(LiteralOptions);

/// Options for the `jieba` Chinese tokenizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JiebaOptions {
    /// Enable Jieba search mode (`search_mode=true|false`).
    pub search_mode: Option<bool>,
    /// Convert Traditional and Simplified Chinese before tokenization.
    pub chinese_convert: Option<ChineseConvert>,
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl JiebaOptions {
    /// Controls Jieba search-mode segmentation (`search_mode=true|false`).
    #[must_use]
    pub fn search_mode(mut self, enabled: bool) -> Self {
        self.search_mode = Some(enabled);
        self
    }

    /// Sets `chinese_convert=<mode>`.
    #[must_use]
    pub fn chinese_convert(mut self, mode: ChineseConvert) -> Self {
        self.chinese_convert = Some(mode);
        self
    }

    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        if let Some(search_mode) = self.search_mode {
            args.push(render_option_arg(
                style,
                &format!("search_mode={search_mode}"),
            ));
        }
        if let Some(mode) = self.chinese_convert {
            args.push(render_option_arg(
                style,
                &format!("chinese_convert={}", mode.as_str()),
            ));
        }
        self.filters.push_args(args, style)?;
        self.field.push_args(args, style)
    }
}

impl_field_option_methods!(JiebaOptions);
impl_token_filter_methods!(JiebaOptions);

/// Options for the `lindera` tokenizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinderaOptions {
    /// Keep whitespace tokens (`keep_whitespace=true|false`).
    pub keep_whitespace: Option<bool>,
    /// Apply Unicode NFKC normalization (`nfkc=true|false`).
    pub nfkc: Option<bool>,
    /// Replace tokens with dictionary reading forms (`reading_form=true|false`).
    pub reading_form: Option<bool>,
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl LinderaOptions {
    /// Controls `keep_whitespace=true|false`.
    #[must_use]
    pub fn keep_whitespace(mut self, enabled: bool) -> Self {
        self.keep_whitespace = Some(enabled);
        self
    }

    /// Controls `nfkc=true|false`.
    #[must_use]
    pub fn nfkc(mut self, enabled: bool) -> Self {
        self.nfkc = Some(enabled);
        self
    }

    /// Controls `reading_form=true|false`. Japanese and Korean only.
    #[must_use]
    pub fn reading_form(mut self, enabled: bool) -> Self {
        self.reading_form = Some(enabled);
        self
    }

    fn push_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        if let Some(keep_whitespace) = self.keep_whitespace {
            args.push(render_option_arg(
                style,
                &format!("keep_whitespace={keep_whitespace}"),
            ));
        }
        if let Some(nfkc) = self.nfkc {
            args.push(render_option_arg(style, &format!("nfkc={nfkc}")));
        }
        if let Some(reading_form) = self.reading_form {
            args.push(render_option_arg(
                style,
                &format!("reading_form={reading_form}"),
            ));
        }
        self.filters.push_args(args, style)?;
        self.field.push_args(args, style)
    }
}

impl_field_option_methods!(LinderaOptions);
impl_token_filter_methods!(LinderaOptions);

/// Options for the `ngram` tokenizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NgramOptions {
    /// Emit only prefix n-grams (`prefix_only=true|false`).
    pub prefix_only: Option<bool>,
    /// Record n-gram positions (`positions=true|false`).
    pub positions: Option<bool>,
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl NgramOptions {
    /// Controls `prefix_only=true|false`.
    #[must_use]
    pub fn prefix_only(mut self, enabled: bool) -> Self {
        self.prefix_only = Some(enabled);
        self
    }

    /// Controls `positions=true|false`.
    #[must_use]
    pub fn positions(mut self, enabled: bool) -> Self {
        self.positions = Some(enabled);
        self
    }
}

impl_field_option_methods!(NgramOptions);
impl_token_filter_methods!(NgramOptions);

/// Options for the `edge_ngram` tokenizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EdgeNgramOptions {
    /// Character classes included in tokens (`token_chars=...`).
    pub token_chars: Option<Vec<TokenChar>>,
    /// Token filters.
    pub filters: TokenFilters,
    /// Per-field index options.
    pub field: FieldOptions,
}

impl EdgeNgramOptions {
    /// Sets the character classes included in tokens (`token_chars=letter,digit,...`).
    #[must_use]
    pub fn token_chars<I>(mut self, chars: I) -> Self
    where
        I: IntoIterator<Item = TokenChar>,
    {
        self.token_chars = Some(chars.into_iter().collect());
        self
    }
}

impl_field_option_methods!(EdgeNgramOptions);
impl_token_filter_methods!(EdgeNgramOptions);

/// A ParadeDB `pg_search` 0.28.4+ tokenizer configuration.
#[derive(Debug, Clone, PartialEq)]
pub enum Tokenizer {
    /// Default Unicode UAX #29 word tokenizer (`pdb.unicode_words`).
    UnicodeWords(UnicodeWordsOptions),
    /// Non-alphanumeric splitting tokenizer (`pdb.simple`).
    Simple(SimpleOptions),
    /// ICU Unicode tokenizer (`pdb.icu`).
    Icu(IcuOptions),
    /// Simple + per-CJK-character tokenizer (`pdb.chinese_compatible`).
    ChineseCompatible(ChineseCompatibleOptions),
    /// Jieba Chinese tokenizer (`pdb.jieba`).
    Jieba(JiebaOptions),
    /// Lindera CJK dictionary tokenizer (`pdb.lindera`).
    Lindera {
        /// Dictionary language.
        language: LinderaLanguage,
        /// Additional token filters and field options.
        options: LinderaOptions,
    },
    /// Exact verbatim literal tokenizer (`pdb.literal`, rejects token filters).
    Literal(LiteralOptions),
    /// Whole-string literal tokenizer that accepts token filters (`pdb.literal_normalized`).
    LiteralNormalized(LiteralNormalizedOptions),
    /// N-gram tokenizer (`pdb.ngram(min, max, ...)`).
    Ngram {
        /// Minimum gram size (`>= 1`).
        min: usize,
        /// Maximum gram size (`>= min`).
        max: usize,
        /// Additional options, token filters, and field options.
        options: NgramOptions,
    },
    /// Edge n-gram tokenizer (`pdb.edge_ngram(min, max, ...)`).
    EdgeNgram {
        /// Minimum gram size (`>= 1`).
        min: usize,
        /// Maximum gram size (`>= min`).
        max: usize,
        /// Additional options, token filters, and field options.
        options: EdgeNgramOptions,
    },
    /// Regular-expression matching tokenizer (`pdb.regex_pattern('...', ...)`).
    RegexPattern {
        /// Regular expression pattern.
        pattern: String,
        /// Additional token filters and field options.
        options: RegexPatternOptions,
    },
    /// Source-code identifier tokenizer (`pdb.source_code`).
    SourceCode(SourceCodeOptions),
    /// Whitespace-delimited tokenizer (`pdb.whitespace`).
    Whitespace(WhitespaceOptions),
}

impl Tokenizer {
    /// Creates a `pdb.unicode_words` tokenizer.
    #[must_use]
    pub fn unicode_words(options: UnicodeWordsOptions) -> Self {
        Self::UnicodeWords(options)
    }

    /// Creates a `pdb.simple` tokenizer.
    #[must_use]
    pub fn simple(options: SimpleOptions) -> Self {
        Self::Simple(options)
    }

    /// Creates a `pdb.icu` tokenizer.
    #[must_use]
    pub fn icu(options: IcuOptions) -> Self {
        Self::Icu(options)
    }

    /// Creates a `pdb.chinese_compatible` tokenizer.
    #[must_use]
    pub fn chinese_compatible(options: ChineseCompatibleOptions) -> Self {
        Self::ChineseCompatible(options)
    }

    /// Creates a `pdb.jieba` tokenizer.
    #[must_use]
    pub fn jieba(options: JiebaOptions) -> Self {
        Self::Jieba(options)
    }

    /// Creates a `pdb.lindera` tokenizer with the given CJK dictionary.
    #[must_use]
    pub fn lindera(language: LinderaLanguage, options: LinderaOptions) -> Self {
        Self::Lindera { language, options }
    }

    /// Creates a `pdb.literal` tokenizer.
    #[must_use]
    pub fn literal(options: LiteralOptions) -> Self {
        Self::Literal(options)
    }

    /// Creates a `pdb.literal_normalized` tokenizer.
    #[must_use]
    pub fn literal_normalized(options: LiteralNormalizedOptions) -> Self {
        Self::LiteralNormalized(options)
    }

    /// Creates a `pdb.ngram(min, max)` tokenizer with default options.
    #[must_use]
    pub fn ngram(min: usize, max: usize) -> Self {
        Self::Ngram {
            min,
            max,
            options: NgramOptions::default(),
        }
    }

    /// Creates a `pdb.ngram(min, max, ...)` tokenizer with custom options.
    #[must_use]
    pub fn ngram_with(min: usize, max: usize, options: NgramOptions) -> Self {
        Self::Ngram { min, max, options }
    }

    /// Creates a `pdb.edge_ngram(min, max)` tokenizer with default options.
    #[must_use]
    pub fn edge_ngram(min: usize, max: usize) -> Self {
        Self::EdgeNgram {
            min,
            max,
            options: EdgeNgramOptions::default(),
        }
    }

    /// Creates a `pdb.edge_ngram(min, max, ...)` tokenizer with custom options.
    #[must_use]
    pub fn edge_ngram_with(min: usize, max: usize, options: EdgeNgramOptions) -> Self {
        Self::EdgeNgram { min, max, options }
    }

    /// Creates a `pdb.regex_pattern(pattern)` tokenizer with default options.
    #[must_use]
    pub fn regex_pattern(pattern: impl Into<String>) -> Self {
        Self::RegexPattern {
            pattern: pattern.into(),
            options: RegexPatternOptions::default(),
        }
    }

    /// Creates a `pdb.regex_pattern(pattern, ...)` tokenizer with custom options.
    #[must_use]
    pub fn regex_pattern_with(pattern: impl Into<String>, options: RegexPatternOptions) -> Self {
        Self::RegexPattern {
            pattern: pattern.into(),
            options,
        }
    }

    /// Creates a `pdb.source_code` tokenizer.
    #[must_use]
    pub fn source_code(options: SourceCodeOptions) -> Self {
        Self::SourceCode(options)
    }

    /// Creates a `pdb.whitespace` tokenizer.
    #[must_use]
    pub fn whitespace(options: WhitespaceOptions) -> Self {
        Self::Whitespace(options)
    }

    /// Parses a tokenizer by name (accepting either `"simple"` or `"pdb.simple"`),
    /// applying token filters and field options.
    ///
    /// Rejects unknown tokenizer names with [`ValidationError::UnknownTokenizer`],
    /// and rejects token filters on `literal` with
    /// [`ValidationError::LiteralRejectsTokenFilters`].
    pub fn from_name(
        name: &str,
        filters: TokenFilters,
        field: FieldOptions,
    ) -> Result<Self, ValidationError> {
        let normalized = name.strip_prefix("pdb.").unwrap_or(name);
        let tok = match normalized {
            "unicode_words" => Self::UnicodeWords(UnicodeWordsOptions {
                remove_emojis: None,
                filters,
                field,
            }),
            "simple" => Self::Simple(StandardTokenizerOptions { filters, field }),
            "icu" => Self::Icu(StandardTokenizerOptions { filters, field }),
            "chinese_compatible" => Self::ChineseCompatible(ChineseCompatibleOptions {
                chinese_convert: None,
                filters,
                field,
            }),
            "jieba" => Self::Jieba(JiebaOptions {
                search_mode: None,
                chinese_convert: None,
                filters,
                field,
            }),
            "literal" => {
                if !filters.is_empty() {
                    return Err(ValidationError::LiteralRejectsTokenFilters);
                }
                Self::Literal(LiteralOptions { field })
            }
            "literal_normalized" => {
                Self::LiteralNormalized(StandardTokenizerOptions { filters, field })
            }
            "source_code" => Self::SourceCode(StandardTokenizerOptions { filters, field }),
            "whitespace" => Self::Whitespace(StandardTokenizerOptions { filters, field }),
            "lindera" | "ngram" | "edge_ngram" | "regex_pattern" => {
                return Err(ValidationError::InvalidOptionValue {
                    option: "tokenizer",
                    value: name.to_string(),
                    reason: "this tokenizer requires positional arguments; use its typed constructor",
                });
            }
            _ => return Err(ValidationError::UnknownTokenizer(name.to_string())),
        };
        tok.validate()?;
        Ok(tok)
    }

    /// Returns the ParadeDB SQL type name (e.g. `"pdb.simple"`).
    #[must_use]
    pub const fn sql_type_name(&self) -> &'static str {
        match self {
            Self::UnicodeWords(_) => PDB_TYPE_TOKENIZER_UNICODE_WORDS,
            Self::Simple(_) => PDB_TYPE_TOKENIZER_SIMPLE,
            Self::Icu(_) => PDB_TYPE_TOKENIZER_ICU,
            Self::ChineseCompatible(_) => PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE,
            Self::Jieba(_) => PDB_TYPE_TOKENIZER_JIEBA,
            Self::Lindera { .. } => PDB_TYPE_TOKENIZER_LINDERA,
            Self::Literal(_) => PDB_TYPE_TOKENIZER_LITERAL,
            Self::LiteralNormalized(_) => PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED,
            Self::Ngram { .. } => PDB_TYPE_TOKENIZER_NGRAM,
            Self::EdgeNgram { .. } => PDB_TYPE_TOKENIZER_EDGE_NGRAM,
            Self::RegexPattern { .. } => PDB_TYPE_TOKENIZER_REGEX,
            Self::SourceCode(_) => PDB_TYPE_TOKENIZER_SOURCE_CODE,
            Self::Whitespace(_) => PDB_TYPE_TOKENIZER_WHITESPACE,
        }
    }

    /// Validates this tokenizer configuration without rendering SQL.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let mut args = Vec::new();
        self.collect_args(&mut args, ArgStyle::SqlCast)
    }

    /// Renders this tokenizer as a ParadeDB SQL cast target
    /// (e.g. `pdb.simple('stemmer=english', 'k1=0.9', 'b=0.3', 'pnorms=true')`).
    ///
    /// ```
    /// use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};
    ///
    /// let sql = Tokenizer::simple(SimpleOptions::default().stemmer("english"))
    ///     .to_sql_cast()
    ///     .unwrap();
    /// assert_eq!(sql, "pdb.simple('stemmer=english')");
    /// ```
    pub fn to_sql_cast(&self) -> Result<String, ValidationError> {
        let mut args = Vec::new();
        self.collect_args(&mut args, ArgStyle::SqlCast)?;
        let ty = self.sql_type_name();
        if args.is_empty() {
            Ok(ty.to_string())
        } else {
            Ok(format!("{ty}({})", args.join(", ")))
        }
    }

    /// Renders this tokenizer for the `WITH (search_tokenizer = '...')` index option.
    ///
    /// ParadeDB parses this value as `simple(stemmer=english)`, with unquoted
    /// `key=value` arguments. Field casts still use quoted SQL arguments.
    pub fn to_search_tokenizer_value(&self) -> Result<String, ValidationError> {
        let mut args = Vec::new();
        self.collect_args(&mut args, ArgStyle::SearchTokenizer)?;
        let short_name = self
            .sql_type_name()
            .strip_prefix("pdb.")
            .unwrap_or(self.sql_type_name());
        if args.is_empty() {
            Ok(short_name.to_string())
        } else {
            Ok(format!("{short_name}({})", args.join(",")))
        }
    }

    fn collect_args(&self, args: &mut Vec<String>, style: ArgStyle) -> Result<(), ValidationError> {
        match self {
            Self::Simple(opts)
            | Self::Icu(opts)
            | Self::LiteralNormalized(opts)
            | Self::SourceCode(opts)
            | Self::Whitespace(opts) => {
                opts.push_args(args, style)?;
            }
            Self::UnicodeWords(opts) => {
                opts.push_args(args, style)?;
            }
            Self::ChineseCompatible(opts) => {
                opts.push_args(args, style)?;
            }
            Self::Literal(opts) => {
                opts.field.push_args(args, style)?;
            }
            Self::Jieba(opts) => {
                opts.push_args(args, style)?;
            }
            Self::Lindera { language, options } => {
                if options.reading_form == Some(true) && *language == LinderaLanguage::Chinese {
                    return Err(ValidationError::InvalidOptionValue {
                        option: "reading_form",
                        value: "true".to_string(),
                        reason: "reading_form is supported for Japanese and Korean Lindera only",
                    });
                }
                args.push(language.as_str().to_string());
                options.push_args(args, style)?;
            }
            Self::Ngram { min, max, options } => {
                if *min == 0 || *max < *min {
                    return Err(ValidationError::InvalidNgramBounds {
                        min: *min,
                        max: *max,
                    });
                }
                if options.positions == Some(true) && min != max {
                    return Err(ValidationError::InvalidNgramPositions {
                        min: *min,
                        max: *max,
                    });
                }
                args.push(min.to_string());
                args.push(max.to_string());
                if let Some(prefix_only) = options.prefix_only {
                    args.push(render_option_arg(
                        style,
                        &format!("prefix_only={prefix_only}"),
                    ));
                }
                if let Some(positions) = options.positions {
                    args.push(render_option_arg(style, &format!("positions={positions}")));
                }
                options.filters.push_args(args, style)?;
                options.field.push_args(args, style)?;
            }
            Self::EdgeNgram { min, max, options } => {
                if *min == 0 || *max < *min {
                    return Err(ValidationError::InvalidNgramBounds {
                        min: *min,
                        max: *max,
                    });
                }
                args.push(min.to_string());
                args.push(max.to_string());
                if let Some(ref chars) = options.token_chars {
                    if chars.is_empty() {
                        return Err(ValidationError::InvalidOptionValue {
                            option: "token_chars",
                            value: String::new(),
                            reason: "must specify at least one token character class",
                        });
                    }
                    let joined = chars
                        .iter()
                        .map(|c| c.as_str())
                        .collect::<Vec<_>>()
                        .join(",");
                    args.push(render_option_arg(style, &format!("token_chars={joined}")));
                }
                options.filters.push_args(args, style)?;
                options.field.push_args(args, style)?;
            }
            Self::RegexPattern { pattern, options } => {
                if pattern.is_empty() {
                    return Err(ValidationError::EmptyRegexPattern);
                }
                args.push(match style {
                    ArgStyle::SqlCast => quote_sql_string(pattern),
                    ArgStyle::SearchTokenizer => pattern.clone(),
                });
                options.push_args(args, style)?;
            }
        }
        Ok(())
    }

    /// Renders this tokenizer as ParadeDB `pdb.match(..., tokenizer => jsonb)` JSON.
    ///
    /// Uses ParadeDB's match JSON type names (`default` for `simple`, `keyword` for
    /// `literal`, `regex` for `regex_pattern`, and `*_lindera` for Lindera). Index-time
    /// field options such as `k1` and `alias` are rejected because they do not apply
    /// at search time.
    ///
    /// ```
    /// use sea_query_paradedb::tokenizer::{Tokenizer, WhitespaceOptions};
    ///
    /// let json = Tokenizer::whitespace(WhitespaceOptions::default())
    ///     .to_match_json()
    ///     .unwrap();
    /// assert_eq!(json["type"], "whitespace");
    /// ```
    pub fn to_match_json(&self) -> Result<serde_json::Value, ValidationError> {
        self.validate()?;
        let mut obj = serde_json::Map::new();
        match self {
            Self::Simple(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "default".into());
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::Icu(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "icu".into());
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::LiteralNormalized(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "literal_normalized".into());
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::SourceCode(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "source_code".into());
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::Whitespace(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "whitespace".into());
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::UnicodeWords(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "unicode_words".into());
                obj.insert(
                    "remove_emojis".into(),
                    opts.remove_emojis.unwrap_or(false).into(),
                );
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::ChineseCompatible(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "chinese_compatible".into());
                if let Some(mode) = opts.chinese_convert {
                    obj.insert("chinese_convert".into(), mode.as_match_json_str().into());
                }
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::Literal(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "keyword".into());
            }
            Self::Jieba(opts) => {
                reject_match_field_options(&opts.field)?;
                obj.insert("type".into(), "jieba".into());
                if let Some(mode) = opts.chinese_convert {
                    obj.insert("chinese_convert".into(), mode.as_match_json_str().into());
                }
                if let Some(search_mode) = opts.search_mode {
                    obj.insert("search_mode".into(), search_mode.into());
                }
                push_filters_json(&mut obj, &opts.filters)?;
            }
            Self::Lindera { language, options } => {
                reject_match_field_options(&options.field)?;
                if options.keep_whitespace.is_some()
                    || options.nfkc.is_some()
                    || options.reading_form.is_some()
                {
                    return Err(ValidationError::InvalidOptionValue {
                        option: "lindera",
                        value: language.as_str().to_string(),
                        reason: "pdb.match JSON cannot express keep_whitespace, nfkc, or reading_form; use a search-time tokenizer cast instead",
                    });
                }
                let ty = match language {
                    LinderaLanguage::Chinese => "chinese_lindera",
                    LinderaLanguage::Japanese => "japanese_lindera",
                    LinderaLanguage::Korean => "korean_lindera",
                };
                obj.insert("type".into(), ty.into());
                push_filters_json(&mut obj, &options.filters)?;
            }
            Self::Ngram { min, max, options } => {
                reject_match_field_options(&options.field)?;
                obj.insert("type".into(), "ngram".into());
                obj.insert("min_gram".into(), (*min as u64).into());
                obj.insert("max_gram".into(), (*max as u64).into());
                obj.insert(
                    "prefix_only".into(),
                    options.prefix_only.unwrap_or(false).into(),
                );
                if let Some(positions) = options.positions {
                    obj.insert("positions".into(), positions.into());
                }
                push_filters_json(&mut obj, &options.filters)?;
            }
            Self::EdgeNgram { min, max, options } => {
                reject_match_field_options(&options.field)?;
                obj.insert("type".into(), "edge_ngram".into());
                obj.insert("min_gram".into(), (*min as u64).into());
                obj.insert("max_gram".into(), (*max as u64).into());
                if let Some(ref chars) = options.token_chars {
                    obj.insert(
                        "token_chars".into(),
                        chars
                            .iter()
                            .map(|c| serde_json::Value::String(c.as_str().to_string()))
                            .collect(),
                    );
                }
                push_filters_json(&mut obj, &options.filters)?;
            }
            Self::RegexPattern { pattern, options } => {
                reject_match_field_options(&options.field)?;
                obj.insert("type".into(), "regex".into());
                obj.insert("pattern".into(), pattern.clone().into());
                push_filters_json(&mut obj, &options.filters)?;
            }
        }
        Ok(serde_json::Value::Object(obj))
    }
}

fn reject_match_field_options(field: &FieldOptions) -> Result<(), ValidationError> {
    if field.is_empty() {
        Ok(())
    } else {
        Err(ValidationError::InvalidOptionValue {
            option: "match_tokenizer",
            value: "field options".to_string(),
            reason: "index field options cannot be used in pdb.match tokenizer JSON",
        })
    }
}

fn capitalize_language(lang: &str) -> String {
    let lower = lang.to_ascii_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn push_filters_json(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    filters: &TokenFilters,
) -> Result<(), ValidationError> {
    filters.validate()?;
    if let Some(lowercase) = filters.lowercase {
        obj.insert("lowercase".into(), lowercase.into());
    }
    if let Some(ref stemmer) = filters.stemmer {
        obj.insert("stemmer".into(), capitalize_language(stemmer).into());
    }
    if let Some(ascii_folding) = filters.ascii_folding {
        obj.insert("ascii_folding".into(), ascii_folding.into());
    }
    if let Some(ref stopwords) = filters.stopwords {
        let langs = stopwords
            .iter()
            .map(|lang| canonicalize_stopword_language(lang))
            .collect::<Result<Vec<_>, _>>()?;
        obj.insert(
            "stopwords_language".into(),
            langs
                .into_iter()
                .map(serde_json::Value::String)
                .collect::<Vec<_>>()
                .into(),
        );
    }
    if let Some(alpha_num_only) = filters.alphanumeric_only {
        obj.insert("alpha_num_only".into(), alpha_num_only.into());
    }
    if let Some(remove_short) = filters.remove_short {
        obj.insert("remove_short".into(), (remove_short as u64).into());
    }
    if let Some(remove_long) = filters.remove_long {
        obj.insert("remove_long".into(), (remove_long as u64).into());
    }
    if let Some(trim) = filters.trim {
        obj.insert("trim".into(), trim.into());
    }
    Ok(())
}

/// Validates a SQL identifier used as a ParadeDB field alias or result alias.
pub fn validate_alias(alias: &str) -> Result<(), ValidationError> {
    validate_ident(alias).map_err(|_| ValidationError::InvalidAlias(alias.to_string()))
}

/// Validates a PostgreSQL identifier used as a partition column or alias.
pub(crate) fn validate_ident(name: &str) -> Result<(), ValidationError> {
    if name.is_empty() || name.len() > 63 {
        return Err(ValidationError::InvalidOptionValue {
            option: "identifier",
            value: name.to_string(),
            reason: "must be 1..=63 ASCII characters matching [A-Za-z_][A-Za-z0-9_]*",
        });
    }
    let mut chars = name.chars();
    let first = chars.next().expect("non-empty checked above");
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(ValidationError::InvalidOptionValue {
            option: "identifier",
            value: name.to_string(),
            reason: "must be 1..=63 ASCII characters matching [A-Za-z_][A-Za-z0-9_]*",
        });
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(ValidationError::InvalidOptionValue {
            option: "identifier",
            value: name.to_string(),
            reason: "must be 1..=63 ASCII characters matching [A-Za-z_][A-Za-z0-9_]*",
        });
    }
    Ok(())
}

fn validate_stemmer_language(lang: &str) -> Result<(), ValidationError> {
    let normalized = lang.to_ascii_lowercase();
    if STEMMER_LANGUAGES.contains(&normalized.as_str()) {
        Ok(())
    } else {
        Err(ValidationError::InvalidOptionValue {
            option: "stemmer",
            value: lang.to_string(),
            reason: "must be a supported Snowball stemmer language",
        })
    }
}

fn validate_stopword_language(lang: &str) -> Result<(), ValidationError> {
    canonicalize_stopword_language(lang).map(|_| ())
}

fn canonicalize_stopword_language(lang: &str) -> Result<String, ValidationError> {
    let normalized = lang.to_ascii_lowercase();
    if let Some(canonical) = STOPWORD_LANGUAGES
        .iter()
        .copied()
        .find(|allowed| *allowed == normalized)
    {
        let mut chars = canonical.chars();
        let first = chars.next().unwrap_or_default().to_ascii_uppercase();
        Ok(format!("{first}{}", chars.as_str()))
    } else {
        Err(ValidationError::InvalidOptionValue {
            option: "stopwords_language",
            value: lang.to_string(),
            reason: "must be a supported stopword language",
        })
    }
}

fn render_option_arg(style: ArgStyle, value: &str) -> String {
    match style {
        ArgStyle::SqlCast => quote_sql_string(value),
        ArgStyle::SearchTokenizer => {
            if value.contains(',')
                || value.contains('\'')
                || value.contains('(')
                || value.contains(')')
            {
                quote_sql_string(value)
            } else {
                value.to_string()
            }
        }
    }
}

/// Quotes a string as a PostgreSQL single-quoted literal, doubling any embedded `'`.
pub(crate) fn quote_sql_string(value: &str) -> String {
    let escaped = value.replace('\'', "''");
    format!("'{escaped}'")
}

/// Formats a finite `f64` cleanly for SQL option literals.
pub(crate) fn format_f64(v: f64) -> String {
    if v == 0.0 {
        "0".to_string()
    } else {
        format!("{v}")
    }
}
