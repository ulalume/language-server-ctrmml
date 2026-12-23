//! The descriptions of the language that completion, hover and the help
//! show. The tables are in `docs.md`.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Serialize;

#[derive(Debug, Default, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct DocEntry {
    /// The command, keyword or value without its arguments.
    pub key: String,
    pub label: String,
    /// The inserted text; a snippet when it has a `$`.
    pub insert: String,
    /// One line.
    pub detail: String,
    /// Markdown; may be empty.
    pub doc: String,
}

/// Everything there is to show, by table.
#[derive(Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct AllDocs {
    pub meta_keywords: Vec<DocEntry>,
    /// These open the suggestions again after they are inserted.
    pub meta_keywords_trigger_suggest: &'static [&'static str],
    pub platform_values: Vec<DocEntry>,
    pub option_values: Vec<DocEntry>,
    pub timesig_values: Vec<DocEntry>,
    pub group_values: Vec<DocEntry>,
    pub instrument_types: Vec<DocEntry>,
    pub instrument_types_trigger_suggest: &'static [&'static str],
    pub at_meta: Vec<DocEntry>,
    pub at_meta_completion_labels: &'static [&'static str],
    pub rate_offset: Vec<DocEntry>,
    pub commands: Vec<DocEntry>,
    /// Parts of notes, which completion does not offer.
    pub help_only_commands: Vec<DocEntry>,
    pub platform_commands: Vec<DocEntry>,
    pub fm_params: Vec<DocEntry>,
    pub two_op_params: Vec<DocEntry>,
    pub track_help_label: &'static str,
    pub track_doc_numeric: &'static str,
    pub track_doc_letters: &'static str,
    pub fm_default_template: &'static str,
    pub channel_descriptions: &'static [&'static str],
    pub completion_trigger_characters: &'static [&'static str],
    /// The parts of a PSG envelope, for hover only.
    #[serde(skip)]
    pub(crate) psg_values: Vec<DocEntry>,
}

static DOCS: LazyLock<AllDocs> = LazyLock::new(|| {
    let mut tables = parse_tables(include_str!("docs.md"));
    let mut table = |name| tables.remove(name).expect("docs.md has every table");
    AllDocs {
        meta_keywords: table("meta_keywords"),
        meta_keywords_trigger_suggest: &["#platform", "#option", "#group", "#timesig"],
        platform_values: table("platform_values"),
        option_values: table("option_values"),
        timesig_values: table("timesig_values"),
        group_values: table("group_values"),
        instrument_types: table("instrument_types"),
        instrument_types_trigger_suggest: &["fm", "pcm"],
        at_meta: table("at_meta"),
        at_meta_completion_labels: &["@<num>", "@M<num>"],
        rate_offset: table("rate_offset"),
        commands: table("commands"),
        help_only_commands: table("help_only_commands"),
        platform_commands: table("platform_commands"),
        fm_params: table("fm_params"),
        two_op_params: table("two_op_params"),
        track_help_label: "A..Z / *<num>",
        track_doc_numeric: TRACK_DOC_NUMERIC,
        track_doc_letters: TRACK_DOC_LETTERS,
        fm_default_template: FM_DEFAULT_TEMPLATE,
        channel_descriptions: CHANNEL_DESCRIPTIONS,
        completion_trigger_characters: COMPLETION_TRIGGER_CHARACTERS,
        psg_values: table("psg_values"),
    }
});

pub fn all_docs() -> &'static AllDocs {
    &DOCS
}

/// The entry for `key`.
pub(crate) fn find_entry<'a>(table: &'a [DocEntry], key: &str) -> Option<&'a DocEntry> {
    table.iter().find(|entry| entry.key == key)
}

/// The entry for the command `key`. Commands that also change a value by a
/// signed number have an entry for that.
pub(crate) fn command_entry(key: &str, signed: bool) -> Option<&'static DocEntry> {
    let is_signed = |entry: &&DocEntry| entry.key == key && entry.label.contains("<-");
    let relative = DOCS.commands.iter().rfind(is_signed).filter(|_| signed);
    relative.or_else(|| find_entry(&DOCS.commands, key))
}

/// Parses `# table`, `## key`, the `field: value` lines after a key, and the
/// text after the blank line below them.
fn parse_tables(source: &str) -> HashMap<&str, Vec<DocEntry>> {
    let mut tables: HashMap<&str, Vec<DocEntry>> = HashMap::new();
    let mut name = "";
    let mut in_fields = false;
    for line in source.lines() {
        if let Some(table) = line.strip_prefix("# ") {
            name = table;
        } else if let Some(key) = line.strip_prefix("## ") {
            in_fields = true;
            tables.entry(name).or_default().push(DocEntry {
                key: key.to_string(),
                label: key.to_string(),
                insert: key.to_string(),
                ..DocEntry::default()
            });
        } else if let Some(entry) = tables.get_mut(name).and_then(|table| table.last_mut()) {
            match line.split_once(':').filter(|_| in_fields) {
                Some((field, value)) => {
                    let value = value.trim().trim_matches('"').to_string();
                    match field {
                        "label" => entry.label = value,
                        "insert" => entry.insert = value,
                        "detail" => entry.detail = value,
                        _ => panic!("unknown field in docs.md: {line}"),
                    }
                }
                None => {
                    in_fields = false;
                    entry.doc += line;
                    entry.doc.push('\n');
                }
            }
        }
    }
    for table in tables.values_mut() {
        *table = table.drain(..).flat_map(per_operator).collect();
    }
    tables
}

/// One entry for each operator when the key has `{op}`.
fn per_operator(entry: DocEntry) -> Vec<DocEntry> {
    let operators = if entry.key.contains("{op}") { 4 } else { 1 };
    (1..=operators)
        .map(|operator| {
            let fill = |text: &str| {
                text.trim_matches('\n')
                    .replace("{op}", &operator.to_string())
            };
            DocEntry {
                key: fill(&entry.key),
                label: fill(&entry.label),
                insert: fill(&entry.insert),
                detail: fill(&entry.detail),
                doc: fill(&entry.doc),
            }
        })
        .collect()
}

/// Goes after an `fm` keyword.
const FM_DEFAULT_TEMPLATE: &str =
    " ; ${1:default}\n; ALG  FB\n    ${2:3}   ${3:4}\n;  AR  DR  SR  RR  SL  TL  KS  ML  DT SSG\n   ${4:31}   ${5:0}   ${6:0}   ${7:5}   ${8:0}   ${9:48}   ${10:0}   ${11:1}   ${12:3}   ${13:0} ; OP1\n   ${14:31}   ${15:0}   ${16:0}   ${17:5}   ${18:0}   ${19:36}   ${20:0}   ${21:1}   ${22:3}   ${23:0} ; OP2\n   ${24:31}   ${25:0}   ${26:0}   ${27:5}   ${28:0}   ${29:24}   ${30:0}   ${31:1}   ${32:3}   ${33:0} ; OP3\n   ${34:31}   ${35:0}   ${36:0}   ${37:5}   ${38:0}   ${39:12}   ${40:0}   ${41:1}   ${42:4}   ${43:0} ; OP4\n";

/// Mega Drive (MDSDRV) channel names of tracks `A`..`P`, by track id.
pub(crate) const CHANNEL_DESCRIPTIONS: &[&str] = &[
    "FM1", "FM2", "FM3", "FM4", "FM5", "FM6", // A..F
    "PSG1", "PSG2", "PSG3",  // G..I
    "Noise", // J
    "PCM2", "PCM3", // K..L
    "Dummy", "Dummy", "Dummy", "Dummy", // M..P
];

/// Characters that open completion.
pub const COMPLETION_TRIGGER_CHARACTERS: &[&str] =
    &["#", "@", "\"", " ", "'", "/", ".", "{", "+", "-", "=", "|"];

const TRACK_DOC_NUMERIC: &str = "Select track by number.\n\n\
`A`..`Z` are shorthand for `*0`..`*25`.\n\n\
On Mega Drive, `*0`..`*15` are the channel/dummy tracks.\n\
`*32` and above are typically used as macro/subroutine tracks.";

const TRACK_DOC_LETTERS: &str = "Select tracks.\n\n\
`A`..`Z` are shorthand for `*0`..`*25`.\n\
`*32` and above are typically used as macro/subroutine tracks.\n\n\
Channel mapping:\n\
- FM = `ABCDEF`\n\
- PSG tone = `GHI`\n\
- PSG noise = `J`\n\
- PCM = `FKL` (shares FM6)\n\
- FM3 Special = `C` + helper tracks\n\
- Usually `MNOP`; `I` and `L` may also be used";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_defaults_to_its_key() {
        let tables = parse_tables("intro\n\n# t\n\n## a\ninsert: \"a \"\n\nx: 1\n\n  y\n\n## b\n");
        let [a, b] = &tables["t"][..] else {
            panic!("two entries");
        };
        assert_eq!((a.label.as_str(), a.insert.as_str()), ("a", "a "));
        assert_eq!(a.doc, "x: 1\n\n  y");
        assert_eq!((b.insert.as_str(), b.doc.as_str()), ("b", ""));
    }

    #[test]
    fn operator_commands_have_one_entry_each() {
        let entry = find_entry(&all_docs().platform_commands, "tl3").unwrap();
        assert_eq!(entry.label, "tl3 <value>");
        assert!(entry.doc.contains("OP3."));
        assert!(find_entry(&all_docs().platform_commands, "tl5").is_none());
    }

    #[test]
    fn signed_numbers_pick_the_relative_command() {
        let label = |key, signed| command_entry(key, signed).unwrap().label.as_str();
        assert_eq!(label("V", false), "V<0..127>");
        assert_eq!(label("V", true), "V<-128..+127>");
        assert_eq!(label("o", true), "o<1..8>");
    }
}
