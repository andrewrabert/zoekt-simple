//! Zoekt's own language tables (zoekt/languages/languages.go and extensions.go at 7b032f6),
//! applied on top of go-enry's data. Statics only.

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::heuristics::{Heuristic, Heuristics, Matcher, Rule};

/// legacyLanguageNames: (go-enry name, name Zoekt exposes). Read backwards it is
/// enryLanguageNames.
pub(crate) static LEGACY_LANGUAGE_NAMES: [(&str, &str); 1] = [("Wolfram Language", "Mathematica")];

/// sgExtraLangsForExts: (extension, extra candidate language).
pub(crate) static EXTRA_LANGUAGES_FOR_EXTENSIONS: [(&str, &str); 1] = [(".c", "C++")];

/// overrideAmbiguousExtensionsMap: extensions that are ambiguous for go-enry but not for Zoekt.
pub(crate) static OVERRIDE_AMBIGUOUS_EXTENSIONS: [(&str, &str); 12] = [
    // Ignoring the uncommon usage of '.cs' for Smalltalk.
    (".cs", "C#"),
    // Ignoring Filterscript; Forth and GLSL commonly use other extensions.
    (".fs", "F#"),
    // Ignoring the uncommon usage of '.html' for Ecmarkup.
    (".html", "HTML"),
    // Ignoring other variants of JSON, such as OASv2-json and OASv3-json.
    (".json", "JSON"),
    // Not considering "GCC Machine Description".
    (".md", "Markdown"),
    // The other main language using '.rs' is RenderScript, which is deprecated.
    (".rs", "Rust"),
    // XML files with '.ts' and '.tsx' extensions in i18n contexts are ignored.
    (".tsx", "TSX"),
    (".ts", "TypeScript"),
    // Ignoring "Adblock Filter List" and "Vim Help File".
    (".txt", "Text"),
    // Ignoring other variants of YAML, such as MiniYAML, OASv2-yaml, OASv3-yaml.
    (".yaml", "YAML"),
    (".yml", "YAML"),
    // Ignoring Pickle, listed next to Pkl in Linguist's heuristics without real support.
    (".pkl", "Pkl"),
];

/// unsupportedByEnryExtensionToNameMap: (extension, language) for languages go-enry does not
/// track. Read by language it is unsupportedByEnryNameToExtensionMap, in this order (Go's
/// reverseMap iterates a map, so its order is unspecified).
pub(crate) static UNSUPPORTED_BY_ENRY_EXTENSIONS: [(&str, &str); 5] = [
    // Apex, see https://developer.salesforce.com/docs/atlas.en-us.apexcode.meta/apexcode/apex_dev_guide.htm
    (".apex", "Apex"),
    (".apxt", "Apex"),
    (".apxc", "Apex"),
    (".trigger", "Apex"),
    (".magik", "Magik"),
];

/// commonBinaryFileExtensionsList, without the leading '.'. Source:
/// https://github.com/sindresorhus/binary-extensions/blob/main/binary-extensions.json
pub(crate) static COMMON_BINARY_FILE_EXTENSIONS: [&str; 261] = [
    "3dm",
    "3ds",
    "3g2",
    "3gp",
    "7z",
    "a",
    "aac",
    "adp",
    "afdesign",
    "afphoto",
    "afpub",
    "ai",
    "aif",
    "aiff",
    "alz",
    "ape",
    "apk",
    "appimage",
    "ar",
    "arj",
    "asf",
    "au",
    "avi",
    "bak",
    "baml",
    "bh",
    "bin",
    "bk",
    "bmp",
    "btif",
    "bz2",
    "bzip2",
    "cab",
    "caf",
    "cgm",
    "class",
    "cmx",
    "cpio",
    "cr2",
    "cur",
    "dat",
    "dcm",
    "deb",
    "dex",
    "djvu",
    "dll",
    "dmg",
    "dng",
    "doc",
    "docm",
    "docx",
    "dot",
    "dotm",
    "dra",
    "DS_Store",
    "dsk",
    "dts",
    "dtshd",
    "dvb",
    "dwg",
    "dxf",
    "ecelp4800",
    "ecelp7470",
    "ecelp9600",
    "egg",
    "eol",
    "eot",
    "epub",
    "exe",
    "f4v",
    "fbs",
    "fh",
    "fla",
    "flac",
    "flatpak",
    "fli",
    "flv",
    "fpx",
    "fst",
    "fvt",
    "g3",
    "gh",
    "gif",
    "graffle",
    "gz",
    "gzip",
    "h261",
    "h263",
    "h264",
    "icns",
    "ico",
    "ief",
    "img",
    "ipa",
    "iso",
    "jar",
    "jpeg",
    "jpg",
    "jpgv",
    "jpm",
    "jxr",
    "key",
    "ktx",
    "lha",
    "lib",
    "lvp",
    "lz",
    "lzh",
    "lzma",
    "lzo",
    "m3u",
    "m4a",
    "m4v",
    "mar",
    "mdi",
    "mht",
    "mid",
    "midi",
    "mj2",
    "mka",
    "mkv",
    "mmr",
    "mng",
    "mobi",
    "mov",
    "movie",
    "mp3",
    "mp4",
    "mp4a",
    "mpeg",
    "mpg",
    "mpga",
    "mxu",
    "nef",
    "npx",
    "numbers",
    "nupkg",
    "o",
    "odp",
    "ods",
    "odt",
    "oga",
    "ogg",
    "ogv",
    "otf",
    "ott",
    "pages",
    "pbm",
    "pcx",
    "pdb",
    "pdf",
    "pea",
    "pgm",
    "pic",
    "png",
    "pnm",
    "pot",
    "potm",
    "potx",
    "ppa",
    "ppam",
    "ppm",
    "pps",
    "ppsm",
    "ppsx",
    "ppt",
    "pptm",
    "pptx",
    "psd",
    "pya",
    "pyc",
    "pyo",
    "pyv",
    "qt",
    "rar",
    "ras",
    "raw",
    "resources",
    "rgb",
    "rip",
    "rlc",
    "rmf",
    "rmvb",
    "rpm",
    "rtf",
    "rz",
    "s3m",
    "s7z",
    "scpt",
    "sgi",
    "shar",
    "snap",
    "sil",
    "sketch",
    "slk",
    "smv",
    "snk",
    "so",
    "stl",
    "suo",
    "sub",
    "swf",
    "tar",
    "tbz",
    "tbz2",
    "tga",
    "tgz",
    "thmx",
    "tif",
    "tiff",
    "tlz",
    "ttc",
    "ttf",
    "txz",
    "udf",
    "uvh",
    "uvi",
    "uvm",
    "uvp",
    "uvs",
    "uvu",
    "viv",
    "vob",
    "war",
    "wav",
    "wax",
    "wbmp",
    "wdp",
    "weba",
    "webm",
    "webp",
    "whl",
    "wim",
    "wm",
    "wma",
    "wmv",
    "wmx",
    "woff",
    "woff2",
    "wrm",
    "wvx",
    "xbm",
    "xif",
    "xla",
    "xlam",
    "xls",
    "xlsb",
    "xlsm",
    "xlsx",
    "xlt",
    "xltm",
    "xltx",
    "xm",
    "xmind",
    "xpi",
    "xpm",
    "xwd",
    "xz",
    "z",
    "zip",
    "zipx",
];

/// sgExtraContentHeuristics[".cls"]'s TeX pattern, matching bytes like the Linguist heuristics.
static CLS_TEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[%\\]").expect("valid Zoekt pattern"));

static CLS_RULES: [Heuristic; 2] = [
    Heuristic::new(&["TeX"], Rule::Or(Matcher::Regex(&CLS_TEX))),
    Heuristic::new(&["Apex"], Rule::Always),
];

/// sgExtraContentHeuristics[".cls"]. (Its ".c" entry reuses go-enry's ".h" heuristics.)
pub(crate) static CLS_HEURISTICS: Heuristics = Heuristics::new(&CLS_RULES);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::{AliasKey, AliasLookup};

    #[test]
    fn override_languages_are_known_to_linguist() {
        for (extension, language) in OVERRIDE_AMBIGUOUS_EXTENSIONS {
            assert_eq!(
                AliasKey::from(language).linguist_language(),
                AliasLookup::Linguist(language),
                "{extension}"
            );
        }
    }

    #[test]
    fn extension_tables_hold_dotted_extensions() {
        let dotted = OVERRIDE_AMBIGUOUS_EXTENSIONS
            .iter()
            .chain(&UNSUPPORTED_BY_ENRY_EXTENSIONS)
            .chain(&EXTRA_LANGUAGES_FOR_EXTENSIONS)
            .map(|&(extension, _)| extension);
        for extension in dotted {
            assert!(
                extension.starts_with('.') && extension.len() > 1,
                "{extension}"
            );
        }
        for extension in COMMON_BINARY_FILE_EXTENSIONS {
            assert!(!extension.starts_with('.'), "{extension}");
        }
    }

    #[test]
    fn cls_heuristics_choose_tex_for_leading_comment_or_command() {
        assert_eq!(
            CLS_HEURISTICS.matching_languages(b"%% class file\n"),
            vec!["TeX"]
        );
        assert_eq!(
            CLS_HEURISTICS.matching_languages(b"\\NeedsTeXFormat{LaTeX2e}\n"),
            vec!["TeX"]
        );
    }

    #[test]
    fn cls_heuristics_choose_apex_otherwise() {
        assert_eq!(
            CLS_HEURISTICS.matching_languages(b"public class A {}"),
            vec!["Apex"]
        );
        assert_eq!(
            CLS_HEURISTICS.matching_languages(b"\n% late comment"),
            vec!["Apex"]
        );
        assert_eq!(CLS_HEURISTICS.matching_languages(b""), vec!["Apex"]);
    }
}
