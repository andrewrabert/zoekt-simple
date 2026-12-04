//! go-enry data/content.go: ContentHeuristics. Each Go regex.MustCompileMultiline pattern gets the
//! "(?m)" prefix go-enry adds and is converted from Go RE2 to Rust syntax with ASCII Perl classes;
//! regex.MustCompileRuby patterns (unsupported by the RE2 backend) are Matcher::RubyOnly.
// Transcribed from github.com/go-enry/go-enry/v2 v2.9.6 (Linguist commit
// 537297cdae3ab05f8d5dd1c03627a5bd73707b19). Do not edit by hand.

use std::sync::LazyLock;

use regex::bytes::Regex;

use crate::heuristics::{Heuristic, Heuristics, Matcher, Rule};

static RE_0: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[.'][ \x{9}]*Dd +(?:[^"\t\n\f\r ]+|"[^"]+")"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[.'][ \x{9}]*Dt +(?:[^"\t\n\f\r ]+|"[^"]+") +"?(?:[1-9]|@[^\t\n\f\r @]+@)"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_2: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[.'][ \x{9}]*Sh +(?:[^"\t\n\f\r ]|"[^"]+")"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_3: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[.'][ \x{9}]*TH +(?:[^"\t\n\f\r ]+|"[^"]+") +"?(?:[1-9]|@[^\t\n\f\r @]+@)"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_4: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[.'][ \x{9}]*SH +(?:[^"\t\n\f\r ]+|"[^"\t\n\f\r ]+)"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_5: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\.(?:[A-Za-z]{2}(?:[\t\n\f\r ]|$)|\\")"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_6: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[a-z][0-9A-Za-z_]*(?:/[a-z][0-9A-Za-z_]*)?(?:<=[0-9]+)?(?:\[(?:<=[0-9]+)?\])?[\t\n\f\r ]+[0-9A-Za-z_]+(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_7: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^---[\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_8: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*[^\t\n\f\r @#0-9A-Za-z_\-]")
        .expect("valid go-enry heuristic pattern")
});
static RE_9: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)(?i:(CODEUNIT|PAGE|PAGEEXTENSION|PAGECUSTOMIZATION|DOTNET|ENUM|ENUMEXTENSION|VALUE|QUERY|REPORT|TABLE|TABLEEXTENSION|XMLPORT|PROFILE|CONTROLADDIN|REPORTEXTENSION|INTERFACE|PERMISSIONSET|PERMISSIONSETEXTENSION|ENTITLEMENT))(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_10: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^comment(?-u:\b).*(;|comment)|^#[^#\x{D}\x{A}]+#$|(?i)(?-u:\b)(integer|real|boolean|string)(?-u:\b)[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*:=[\t\n\f\r ]*|(?i)^begin[\t\n\f\r [^\t\n\f\r ]]*^end").expect("valid go-enry heuristic pattern")
});
static RE_11: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\{[\t\n\f\r ]*(?:application|'application')[\t\n\f\r ]*,[\t\n\f\r ]*(?:[a-z]+[0-9A-Za-z_@]*|'[^']+')[\t\n\f\r ]*,[\t\n\f\r ]*\[(?:.|[\x{D}\x{A}])*\][\t\n\f\r ]*\}\.[ \x{9}]*$").expect("valid go-enry heuristic pattern")
});
static RE_12: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?:package(?:[\t\n\f\r ]+[0-9A-Za-z_.]+)?[\t\n\f\r ]+(?:\{|$)|import[\t\n\f\r ]+[0-9A-Za-z_.*]+[\t\n\f\r ]*;|(?:intrinsic[\t\n\f\r ]+)class[\t\n\f\r ]+[0-9A-Za-z_<>.]+|[\t\n\f\r ]+class[\t\n\f\r ]+extends[\t\n\f\r ]+[0-9A-Za-z_<>.]+|(?:(?:public|protected|private|static)[\t\n\f\r ]+)*(?:(?:var|const|local)[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*:[\t\n\f\r ]*[0-9A-Za-z_<>.]+(?:[\t\n\f\r ]*=.*)?[\t\n\f\r ]*;|function[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*\((?:[\t\n\f\r ]*[0-9A-Za-z_]+[\t\n\f\r ]*:[\t\n\f\r ]*[0-9A-Za-z_<>.]+[\t\n\f\r ]*(,[\t\n\f\r ]*[0-9A-Za-z_]+[\t\n\f\r ]*:[\t\n\f\r ]*[0-9A-Za-z_<>.]+[\t\n\f\r ]*)*)?\)))").expect("valid go-enry heuristic pattern")
});
static RE_13: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(----[\- ]BEGIN|ssh-(rsa|dss)) ").expect("valid go-enry heuristic pattern")
});
static RE_14: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[=\-]+[\t\n\f\r ]|\{\{[A-Za-z]").expect("valid go-enry heuristic pattern")
});
static RE_15: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(//.+|((import|export)[\t\n\f\r ]+)?(function|int|float|char)[\t\n\f\r ]+((room|repeatedly|on|game)_)?([A-Za-z]+[A-Za-z_0-9]+)[\t\n\f\r ]*[;(])").expect("valid go-enry heuristic pattern")
});
static RE_16: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)mov[\t\n\f\r ]+[^\t\n\f\r ]{2,},")
        .expect("valid go-enry heuristic pattern")
});
static RE_17: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?im)(?-u:\b)moveq(?:\.l)?[\t\n\f\r ]+#(?:\$-?[0-9a-f]{1,3}|%[0-1]{1,8}|-?[0-9]{1,3}),[\t\n\f\r ]*d[0-7](?-u:\b)|(?im)^[\t\n\f\r ]*move(?:\.[bwl])?[\t\n\f\r ]+(?:sr|usp),[\t\n\f\r ]*[^\t\n\f\r ]+|(?im)^[\t\n\f\r ]*move\.[bwl][\t\n\f\r ]+.*(?-u:\b)[ad][0-9]|(?im)^[\t\n\f\r ]*movem\.[bwl](?-u:\b)|(?im)^[\t\n\f\r ]*move[mp](?:\.[wl])?(?-u:\b)|(?im)^[\t\n\f\r ]*btst(?-u:\b)|(?im)^[\t\n\f\r ]*dbra(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_18: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^SymbolType[ \x{9}]").expect("valid go-enry heuristic pattern")
});
static RE_19: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\A[^0-9A-Za-z_]{0,3}(?:.*(?:\x{D}?\x{A}|\x{D})){0,9}B4(?:J|A|R|i)=true")
        .expect("valid go-enry heuristic pattern")
});
static RE_20: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[ \x{9}]*#(?:define|endif|endmacro|ifn?def|include|lang|macro|pragma)(?:$|[\t\n\f\r ])|(?i)^[ \x{9}]*dim( shared)? [a-z_][a-z0-9_]* as [a-z_][a-z0-9_]* ptr").expect("valid go-enry heuristic pattern")
});
static RE_21: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[ \x{9}]*return ").expect("valid go-enry heuristic pattern")
});
static RE_22: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)[ \x{9}]*gosub ").expect("valid go-enry heuristic pattern")
});
static RE_23: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\A[\t\n\f\r ]*[0-9]").expect("valid go-enry heuristic pattern")
});
static RE_24: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[ ]*(CONST|DIM|REDIM|DEFINT|PRINT|DECLARE (SUB|FUNCTION)|FUNCTION|SUB) |(#|$)lang:?[\t\n\f\r ]*"?qb"?|(?i)'\$INCLUDE:|(?i)^[ ]*CLS[ ]*('|:|\x{D}|\x{A})|(?i)^[ ]*OPTION _EXPLICIT|(?i)^[ ]*DIM SHARED |(?i)^[ ]*PRINT "|(?i) As _(Byte|Offset|MEM)|(?i)^[ ]*_(DISPLAY|DEST|CONSOLE|SOURCE|FREEIMAGE|PALETTECOLOR|PRINTSTRING|LOADFONT|PUTIMAGE)|(?i)^[ ]*_(TITLE|PLAYMOD) "|(?i)^[ ]*_(LIMIT|SCREEN|DELAY) \.?[0-9]+|(?i)(?-u:\b)_(MOUSEBUTTON|NEWIMAGE|KEYDOWN|WIDTH|HEIGHT)\(|(?i)^[ ]*\$(CONSOLE|CHECKING):|(?i)^[ ]*\$(FULLSCREEN|RESIZE|STATIC|DYNAMIC|NOPREFIX|SCREENSHOW|SCREENHIDE|EXEICON)(?-u:\b)"#).expect("valid go-enry heuristic pattern")
});
static RE_25: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)(?-u:\b)(?:VBA|[vV]ba)(?:(?-u:\b)|[0-9A-Z_])|^[ ]*(?:Public|Private)? Declare PtrSafe (?:Sub|Function)(?-u:\b)|^[ ]*#If Win64(?-u:\b)|^[ ]*(?:Dim|Const) [0-9a-zA-Z_]*[ ]*As Long(?:Ptr|Long)(?-u:\b)|^[ ]*Option (?:Private Module|Compare Database)(?-u:\b)|(?: |\()(?:Access|Excel|Outlook|PowerPoint|Visio|Word|VBIDE)\.[0-9A-Za-z_]|(?-u:\b)(?:(?:Active)?VBProjects?|VBComponents?|Application\.(?:VBE|ScreenUpdating))(?-u:\b)|(?-u:\b)(?:ThisDrawing|AcadObject|Active(?:Explorer|Inspector|Window\.Presentation|Presentation|Document)|Selection\.(?:Document|Find|Paragraphs|Range))(?-u:\b)|(?-u:\b)(?:(?:This|Active)?Workbooks?|Worksheets?|Active(?:Sheet|Chart|Cell)|WorksheetFunction)(?-u:\b)|(?-u:\b)(?:Range\(".*|Cells\([0-9a-zA-Z_]*, (?:[0-9a-zA-Z_]*|"[a-zA-Z]{1,3}"))\)"#).expect("valid go-enry heuristic pattern")
});
static RE_26: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ ]*Attribute VB_Name = ").expect("valid go-enry heuristic pattern")
});
static RE_27: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(<^[\t\n\f\r ]*; |End Function)").expect("valid go-enry heuristic pattern")
});
static RE_28: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(# |include|require|inherit)(?-u:\b)")
        .expect("valid go-enry heuristic pattern")
});
static RE_29: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\((def|defn|defmacro|let)[\t\n\f\r ]")
        .expect("valid go-enry heuristic pattern")
});
static RE_30: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-m)^[\t\n\f\r ]*using[\t\n\f\r ]+(System|Beefy)(\.(.*))?;[\t\n\f\r ]*$")
        .expect("valid go-enry heuristic pattern")
});
static RE_31: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)(?-m)^[\t\n\f\r ]*#include[\t\n\f\r ]+".*";[\t\n\f\r ]*$|[\t\n\f\r ]fprintf[\t\n\f\r ]*\("#).expect("valid go-enry heuristic pattern")
});
static RE_32: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)(>\+>|>\+<)").expect("valid go-enry heuristic pattern"));
static RE_33: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^(?i:<pre[\t\n\f\r ]+class)[\t\n\f\r ]*=[\t\n\f\r ]*('|"|(?-u:\b))metadata(?-u:\b)('|"|(?-u:\b))[^>\x{D}\x{A}]*>"#).expect("valid go-enry heuristic pattern")
});
static RE_34: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^[\t\n\f\r ]*(?:sub[\t\n\f\r ]*[0-9A-Za-z_]+\(.*?\))|(?::[\t\n\f\r ]*sub\(.*?\))$)|(?i:^[\t\n\f\r ]*(end[\t\n\f\r ]sub)$)|(?i:^[\t\n\f\r ]*(?:function[\t\n\f\r ]*[0-9A-Za-z_]+\(.*?\)[\t\n\f\r ]*as[\t\n\f\r ]*[0-9A-Za-z_]*)|(?::[\t\n\f\r ]*function\(.*?\)[\t\n\f\r ]*as[\t\n\f\r ]*[0-9A-Za-z_]*)$)|(?i:^[\t\n\f\r ]*(end[\t\n\f\r ]function)$)").expect("valid go-enry heuristic pattern")
});
static RE_35: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^package[\t\n\f\r ]+[A-Za-z_][A-Za-z0-9_']*(?:[\t\n\f\r ]*\(|[\t\n\f\r ]+where)",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_36: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)ENTRY[\t\n\f\r ]*\{").expect("valid go-enry heuristic pattern")
});
static RE_37: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([\t\n\f\r ]*)(?i:<Project|<Import|<Property|<?xml|xmlns)")
        .expect("valid go-enry heuristic pattern")
});
static RE_38: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(^([\t\n\f\r ]*)%lang([\t\n\f\r ]+)([A-Za-z0-9_]+))|(^([\t\n\f\r ]*)%builtins([\t\n\f\r ]+)([A-Za-z0-9_]+[\t\n\f\r ]*)*$)|(^([\t\n\f\r ]*)from([\t\n\f\r ]+)starkware\.(cairo|starknet)\.([A-Za-z0-9_.\t\n\f\r ]+?)import)|(,[\t\n\f\r ]*ap\+\+;$)|(;[\t\n\f\r ]*ap\+\+$)").expect("valid go-enry heuristic pattern")
});
static RE_39: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*#[\t\n\f\r ]*(?i:if|ifdef|ifndef|define|command|xcommand|translate|xtranslate|include|pragma|undef)(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_40: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*\((?i:defun|in-package|defpackage) ")
        .expect("valid go-enry heuristic pattern")
});
static RE_41: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^class").expect("valid go-enry heuristic pattern"));
static RE_42: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)/\* |// |^\}").expect("valid go-enry heuristic pattern"));
static RE_43: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ ]*VERSION [0-9]\.[0-9] CLASS").expect("valid go-enry heuristic pattern")
});
static RE_44: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*BEGIN(?:\x{D}?\x{A}|\x{D})[\t\n\f\r ]*MultiUse[\t\n\f\r ]*=.*(?:\x{D}?\x{A}|\x{D})[\t\n\f\r ]*Persistable[\t\n\f\r ]*=").expect("valid go-enry heuristic pattern")
});
static RE_45: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*\\(?:NeedsTeXFormat|ProvidesClass)\{")
        .expect("valid go-enry heuristic pattern")
});
static RE_46: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^Class[\t\n\f\r ]").expect("valid go-enry heuristic pattern")
});
static RE_47: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[\t\n\f\r ]*(?:end[\t\n\f\r ]+(?:class|interface)\.|(?:class|interface)[\t\n\f\r ]+[a-z_][a-z0-9_#$%\&\-]*:)").expect("valid go-enry heuristic pattern")
});
static RE_48: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[DGMT][0-9]{2}\*(?:\x{D}?\x{A}|\x{D})")
        .expect("valid go-enry heuristic pattern")
});
static RE_49: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)![0-9A-Za-z_\t\n\f\r ]+methodsFor: ").expect("valid go-enry heuristic pattern")
});
static RE_50: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(using[\t\n\f\r ]+[A-Z][\t\n\f\r 0-9A-Za-z_.]+;|namespace[\t\n\f\r ]*[0-9A-Za-z_.]+[\t\n\f\r ]*(\{|;)|//)").expect("valid go-enry heuristic pattern")
});
static RE_51: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*#[\t\n\f\r ]*(?:using|insert|include|define|namespace)[ \x{9}]+[0-9A-Za-z_]|^[\t\n\f\r ]*((?:autoexec|private)[\t\n\f\r ]+){0,2}function[\t\n\f\r ]+((?:autoexec|private)[\t\n\f\r ]+){0,2}[0-9A-Za-z_]+[\t\n\f\r ]*\(|(?-u:\b)(?:level|self)[ \x{9}]+thread[ \x{9}]+(?:\[\[[ \x{9}]*([0-9A-Za-z_]+\.)+[ \x{9}]*\]\]|[0-9A-Za-z_]+)[ \x{9}]*\([^\x{D}\x{A})]*\)[ \x{9}]*;|^[ \x{9}]*#[ \x{9}]*(?:precache|using_animtree)[ \x{9}]*\(").expect("valid go-enry heuristic pattern")
});
static RE_52: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^[\t\n\f\r ]*(<\?xml|xmlns))").expect("valid go-enry heuristic pattern")
});
static RE_53: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(^\|[\t\n\f\r ]*(where|extend|project|limit|summarize))|(^\.[0-9A-Za-z_]+)")
        .expect("valid go-enry heuristic pattern")
});
static RE_54: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^module[\t\n\f\r ]+[0-9A-Za-z_.]*[\t\n\f\r ]*;|import[\t\n\f\r ]+[0-9A-Za-z_\t\n\f\r ,.:]*;|[0-9A-Za-z_]+[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*\(.*\)(?:\(.*\))?[\t\n\f\r ]*\{[^}]*\}|unittest[\t\n\f\r ]*(?:\(.*\))?[\t\n\f\r ]*\{[^}]*\}").expect("valid go-enry heuristic pattern")
});
static RE_55: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([0-9A-Za-z_]+:[0-9A-Za-z_]*:[0-9A-Za-z_]*:[0-9A-Za-z_]*|BEGIN|END|provider[\t\n\f\r ]+|(tick|profile)-[0-9A-Za-z_]+[\t\n\f\r ]+\{[^}]*\}|#pragma[\t\n\f\r ]+D[\t\n\f\r ]+(option|attributes|depends_on)[\t\n\f\r ]|#pragma[\t\n\f\r ]+ident[\t\n\f\r ])").expect("valid go-enry heuristic pattern")
});
static RE_56: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)([/\\].*:[\t\n\f\r ]+.*[\t\n\f\r ]\\$|: \\$|^[ %]:|^[0-9A-Za-z_\t\n\f\r /\\.]+[0-9A-Za-z_]+\.[0-9A-Za-z_]+[\t\n\f\r ]*:[\t\n\f\r ]+[0-9A-Za-z_\t\n\f\r /\\.]+[0-9A-Za-z_]+\.[0-9A-Za-z_]+)").expect("valid go-enry heuristic pattern")
});
static RE_57: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)# Microsoft Developer Studio Generated Build File")
        .expect("valid go-enry heuristic pattern")
});
static RE_58: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)(?-u:\b)process[\t\n\f\r ]*[(=]|(?-u:\b)(library|import)[\t\n\f\r ]*\([\t\n\f\r ]*"|(?-u:\b)declare[\t\n\f\r ]+(name|version|author|copyright|license)[\t\n\f\r ]+""#).expect("valid go-enry heuristic pattern")
});
static RE_59: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(def|var)[\t\n\f\r ]+(.+):=|^[\t\n\f\r ]*(def|to)[\t\n\f\r ]+([0-9A-Za-z_]+)(\(.+\))?[\t\n\f\r ]+\{|^[\t\n\f\r ]*(when)[\t\n\f\r ]+(\(.+\))[\t\n\f\r ]+->[\t\n\f\r ]+\{").expect("valid go-enry heuristic pattern")
});
static RE_60: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*[0-9A-Za-z_]+[\t\n\f\r ]*(?:,[\t\n\f\r ]*[0-9A-Za-z_]+)*[:][\t\n\f\r ]*[0-9A-Za-z_]+[\t\n\f\r ]|^[\t\n\f\r ]*[0-9A-Za-z_]+[\t\n\f\r ]*(?:\([\t\n\f\r ]*[0-9A-Za-z_]+[:][^)]+\))?(?:[:][\t\n\f\r ]*[0-9A-Za-z_]+)?(?:--.+[\t\n\f\r ]+)*[\t\n\f\r ]+(?:do|local)[\t\n\f\r ]|^[\t\n\f\r ]*(?:across|deferred|elseif|ensure|feature|from|inherit|inspect|invariant|note|once|require|undefine|variant|when)[\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_61: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*namespace[\t\n\f\r ]|^[\t\n\f\r ]*(?:public[\t\n\f\r ]+)?include[\t\n\f\r ]|^[\t\n\f\r ]*(?:(?:public|export|global)[\t\n\f\r ]+)?(?:atom|constant|enum|function|integer|object|procedure|sequence|type)[\t\n\f\r ]").expect("valid go-enry heuristic pattern")
});
static RE_62: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[^#]+:-").expect("valid go-enry heuristic pattern"));
static RE_63: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m):=").expect("valid go-enry heuristic pattern"));
static RE_64: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?:%%|main[\t\n\f\r ]*\(.*?\)[\t\n\f\r ]*->)")
        .expect("valid go-enry heuristic pattern")
});
static RE_65: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)//|["']use strict["']|export[\t\n\f\r ]+default[\t\n\f\r ]|/\*(?:.|[\x{D}\x{A}])*?\*/"#).expect("valid go-enry heuristic pattern")
});
static RE_66: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*@moduledoc[\t\n\f\r ]|^[\t\n\f\r ]*(?:cond|import|quote|unless)[\t\n\f\r ]|^[\t\n\f\r ]*def(?:exception|impl|macro|module|protocol)[(\t\n\f\r ]").expect("valid go-enry heuristic pattern")
});
static RE_67: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^: ").expect("valid go-enry heuristic pattern"));
static RE_68: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)flowop").expect("valid go-enry heuristic pattern"));
static RE_69: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^(?i:[c*][^abd-z]|      (subroutine|program|end|data)[\t\n\f\r ]|[\t\n\f\r ]*!)",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_70: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(: |also |new-device|previous )").expect("valid go-enry heuristic pattern")
});
static RE_71: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(import|module|package|data|type) ")
        .expect("valid go-enry heuristic pattern")
});
static RE_72: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ ]*VERSION [0-9]\.[0-9]{2}").expect("valid go-enry heuristic pattern")
});
static RE_73: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*Begin[\t\n\f\r ]+\{[0-9A-Z\-]*\}[\t\n\f\r ]?")
        .expect("valid go-enry heuristic pattern")
});
static RE_74: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*Begin[\t\n\f\r ]+VB\.Form[\t\n\f\r ]+")
        .expect("valid go-enry heuristic pattern")
});
static RE_75: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)\ATYPE=VIEW").expect("valid go-enry heuristic pattern"));
static RE_76: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(: |new-device)").expect("valid go-enry heuristic pattern"));
static RE_77: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(#light|import|let|module|namespace|open|type)")
        .expect("valid go-enry heuristic pattern")
});
static RE_78: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(#version|precision|uniform|varying|vec[234])")
        .expect("valid go-enry heuristic pattern")
});
static RE_79: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)#include|#pragma[\t\n\f\r ]+(rs|version)|__attribute__")
        .expect("valid go-enry heuristic pattern")
});
static RE_80: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:<|[a-zA-Z\-][a-zA-Z0-9_\-]+[ \x{9}]+[0-9A-Za-z_])|\$\{[0-9A-Za-z_]+[^\x{D}\x{A}]*?\}|^[ \x{9}]*(?:<#--.*?-->|<#(?:[a-z]+)[\t\n\f\r ][^>]*>.*?</#(?:[a-z]+)>|\[#--.*?--\]|\[#(?:[a-z]+)[\t\n\f\r ][^\]]*\].*?\[#(?:[a-z]+)\])").expect("valid go-enry heuristic pattern")
});
static RE_81: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^-?[a-zA-Z][a-zA-Z0-9_\-]* *=|\{\$-?[a-zA-Z][\-0-9A-Za-z_]*(?:\.[a-zA-Z][\-0-9A-Za-z_]*)?\}").expect("valid go-enry heuristic pattern")
});
static RE_82: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)[\t\n\f\r ]*(Declare|BindGlobal|KeyDependentOperation|Install(Method|GlobalFunction)|SetPackageInfo)").expect("valid go-enry heuristic pattern")
});
static RE_83: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[MG][0-9]+(?:\x{D}?\x{A}|\x{D})").expect("valid go-enry heuristic pattern")
});
static RE_84: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)[\t\n\f\r ]*(Declare|BindGlobal|KeyDependentOperation)")
        .expect("valid go-enry heuristic pattern")
});
static RE_85: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)[\t\n\f\r ]*(extends|var|const|enum|func|class|signal|tool|yield|assert|onready)",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_86: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^[\t\n\f\r ]*(graph|node)[\t\n\f\r ]+\[$)")
        .expect("valid go-enry heuristic pattern")
});
static RE_87: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[DGMT][0-9]{2}\*$").expect("valid go-enry heuristic pattern")
});
static RE_88: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^#version[\t\n\f\r ]+[0-9]+(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_89: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^uses (java|gw)\.").expect("valid go-enry heuristic pattern")
});
static RE_90: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\[indent=[0-9]+\]").expect("valid go-enry heuristic pattern")
});
static RE_91: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^G0.").expect("valid go-enry heuristic pattern"));
static RE_92: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[\t\n\f\r ]*(@(interface|class|protocol|property|end|synchronised|selector|implementation)(?-u:\b)|#import[\t\n\f\r ]+.+\.h[">])"#).expect("valid go-enry heuristic pattern")
});
static RE_93: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*#[\t\n\f\r ]*include <(cstdint|string|vector|map|list|array|bitset|queue|stack|forward_list|unordered_map|unordered_set|(i|o|io)stream)>|^[\t\n\f\r ]*template[\t\n\f\r ]*<|^[ \x{9}]*(try|constexpr)|^[ \x{9}]*catch[\t\n\f\r ]*\(|^[ \x{9}]*(class|(using[ \x{9}]+)?namespace)[\t\n\f\r ]+[0-9A-Za-z_]+|^[ \x{9}]*(private|public|protected):$|__has_cpp_attribute|__cplusplus >|std::[0-9A-Za-z_]+").expect("valid go-enry heuristic pattern")
});
static RE_94: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)<\?hh").expect("valid go-enry heuristic pattern"));
static RE_95: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)<emu-(?:alg|annex|biblio|clause|eqn|example|figure|gann|gmod|gprose|grammar|intro|not-ref|note|nt|prodref|production|rhs|table|t|xref)(?:$|[\t\n\f\r ]|>)").expect("valid go-enry heuristic pattern")
});
static RE_96: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \x{9}]*%[a-z_]+(?-u:\b)|^%[{}]$").expect("valid go-enry heuristic pattern")
});
static RE_97: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)mov[\t\n\f\r ]+[^\t\n\f\r ]+,|^[\t\n\f\r ]+(i?)db[\t\n\f\r ]+[a-z0-9]")
        .expect("valid go-enry heuristic pattern")
});
static RE_98: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\A[\t\n\f\r ]*[{\[]").expect("valid go-enry heuristic pattern")
});
static RE_99: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<\?(?:php)?").expect("valid go-enry heuristic pattern"));
static RE_100: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^public[\t\n\f\r ]+(?:SharedPlugin(?:[\t\n\f\r ]+|:)__pl_[0-9A-Za-z_]+[\t\n\f\r ]*=(?:[\t\n\f\r ]*\{)?|(?:void[\t\n\f\r ]+)?__pl_[0-9A-Za-z_]+_SetNTVOptional\(\)(?:[\t\n\f\r ]*\{)?)|^methodmap[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]+<[\t\n\f\r ]+[0-9A-Za-z_]+|^[\t\n\f\r ]*MarkNativeAsOptional[\t\n\f\r ]*\(").expect("valid go-enry heuristic pattern")
});
static RE_101: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[\t\n\f\r ]*include[\t\n\f\r ]*\([\t\n\f\r ]*(?:"|')[\\/0-9A-Za-z_\-.:\t\n\f\r ]+\.(?:nasl|inc)[\t\n\f\r ]*(?:"|')[\t\n\f\r ]*\)[\t\n\f\r ]*;|^[\t\n\f\r ]*(?:global|local)_var[\t\n\f\r ]+(?:[0-9A-Za-z_]+(?:[\t\n\f\r ]*=[\t\n\f\r ]*[0-9A-Za-z_\-"']+)?[\t\n\f\r ]*)(?:,[\t\n\f\r ]*[0-9A-Za-z_]+(?:[\t\n\f\r ]*=[\t\n\f\r ]*[0-9A-Za-z_\-"']+)?[\t\n\f\r ]*)*[\t\n\f\r ]*;|^[\t\n\f\r ]*namespace[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*\{|^[\t\n\f\r ]*object[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*(?:extends[\t\n\f\r ]+[0-9A-Za-z_]+(?:::[0-9A-Za-z_]+)?)?[\t\n\f\r ]*\{|^[\t\n\f\r ]*(?:public[\t\n\f\r ]+|private[\t\n\f\r ]+|[\t\n\f\r ]*)function[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*\([0-9A-Za-z_\t\n\f\r ,]*\)[\t\n\f\r ]*\{"#).expect("valid go-enry heuristic pattern")
});
static RE_102: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*#(declare|local|macro|while)[\t\n\f\r ]")
        .expect("valid go-enry heuristic pattern")
});
static RE_103: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^[\t\n\f\r ]*\{\$(?:mode|ifdef|undef|define)[ ]+[a-z0-9_]+\})|^[\t\n\f\r ]*end[.;][\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_104: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^inherit([\t\n\f\r ]+[0-9A-Za-z_.\-]+)+[\t\n\f\r ]*$")
        .expect("valid go-enry heuristic pattern")
});
static RE_105: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?m)^(?i)[^"m]*mov[\t\n\f\r ]+[^\t\n\f\r ]+,|^[\t\n\f\r ]+(?i)db[\t\n\f\r ]+[a-z0-9]"#,
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_106: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)"swagger":[\t\n\f\r ]?"2.[0-9.]+""#).expect("valid go-enry heuristic pattern")
});
static RE_107: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)"openapi":[\t\n\f\r ]?"3.[0-9.]+""#).expect("valid go-enry heuristic pattern")
});
static RE_108: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^schema [A-Za-z0-9_\-]+|^\}$|[\t\n\f\r ]*\}[\t\n\f\r ]*")
        .expect("valid go-enry heuristic pattern")
});
static RE_109: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^requires[\t\n\f\r ]+"[^"]+"$|^syntax[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]+::=.*|^endmodule$"#).expect("valid go-enry heuristic pattern")
});
static RE_110: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\(def(un|macro)[\t\n\f\r ]").expect("valid go-enry heuristic pattern")
});
static RE_111: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(%[%{}]xs|<.*>)").expect("valid go-enry heuristic pattern"));
static RE_112: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\.[A-Za-z]{2}([\t\n\f\r ]|$)").expect("valid go-enry heuristic pattern")
});
static RE_113: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\((de|class|rel|code|data|must)[\t\n\f\r ]")
        .expect("valid go-enry heuristic pattern")
});
static RE_114: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^import [a-z]").expect("valid go-enry heuristic pattern"));
static RE_115: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^import [A-Z]").expect("valid go-enry heuristic pattern"));
static RE_116: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*\(define ").expect("valid go-enry heuristic pattern")
});
static RE_117: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)(?:^|[\t\n\f\r ])symbol(?:$|[\t\n\f\r ])|(?:^|[\t\n\f\r ])rule(?:$|[\t\n\f\r ])",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_118: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[\t\n\f\r ]*(?:minimize|minimum|min|maximize|maximum|max)(?:[\t\n\f\r ]+multi-objectives)?[\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_119: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*#(?:include|const|program|script|show|minimize|maximize|heuristic|project|edge|theory|defined)(?-u:\b)|^[\t\n\f\r ]*(?:[A-Za-z_][0-9A-Za-z_]*(?:\([^)]*\))?[\t\n\f\r ]*:-|:-)[\t\n\f\r ][^.]*\.|^[\t\n\f\r ]*[a-z_][a-zA-Z0-9_]*(?:\([^)]*\))?[\t\n\f\r ]*\.[\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_120: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*package[\t\n\f\r ]*[0-9A-Za-z_./*\t\n\f\r ]*[\t\n\f\r ]*\{")
        .expect("valid go-enry heuristic pattern")
});
static RE_121: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m):- module").expect("valid go-enry heuristic pattern"));
static RE_122: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[\t\n\f\r ]*;").expect("valid go-enry heuristic pattern"));
static RE_123: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)\(\*").expect("valid go-enry heuristic pattern"));
static RE_124: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)\*\)$").expect("valid go-enry heuristic pattern"));
static RE_125: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[\t\n\f\r ]*%").expect("valid go-enry heuristic pattern"));
static RE_126: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[0-9A-Za-z_]+[\t\n\f\r ]*:[\t\n\f\r ]*module[\t\n\f\r ]*\{")
        .expect("valid go-enry heuristic pattern")
});
static RE_127: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)AC_DEFUN|AC_PREREQ|AC_INIT|^_?m4_").expect("valid go-enry heuristic pattern")
});
static RE_128: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)tag:unity3d.com").expect("valid go-enry heuristic pattern"));
static RE_129: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[ \x{9}]*(/\*[\t\n\f\r ]*)?MessageId=|^\.$")
        .expect("valid go-enry heuristic pattern")
});
static RE_130: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^dnl|^divert\((?:-?[0-9]+)?\)|^[0-9A-Za-z_]+\(`[^\x{D}\x{A}]*?'[),]")
        .expect("valid go-enry heuristic pattern")
});
static RE_131: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)(?:using|module|function|class|var)[\t\n\f\r ]+[0-9A-Za-z_]")
        .expect("valid go-enry heuristic pattern")
});
static RE_132: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(^[\-A-Za-z0-9=#!*\[|>])|</|\A\z").expect("valid go-enry heuristic pattern")
});
static RE_133: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(;;|\(define_)").expect("valid go-enry heuristic pattern"));
static RE_134: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)(^[\t\n\f\r ]*module)|let rec |match[\t\n\f\r ]+([^\t\n\f\r ]+[\t\n\f\r ])+with",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_135: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)=> |case[\t\n\f\r ]+([^\t\n\f\r ]+[\t\n\f\r ])+of")
        .expect("valid go-enry heuristic pattern")
});
static RE_136: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)<!ENTITY ").expect("valid go-enry heuristic pattern"));
static RE_137: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)(NEURON|INITIAL|UNITS)(?-u:\b)")
        .expect("valid go-enry heuristic pattern")
});
static RE_138: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?i:MODULE|END) [0-9A-Za-z_.]+;")
        .expect("valid go-enry heuristic pattern")
});
static RE_139: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(alias|def|from|fn|import|struct|trait)[\t\n\f\r ]")
        .expect("valid go-enry heuristic pattern")
});
static RE_140: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*<\?xml").expect("valid go-enry heuristic pattern")
});
static RE_141: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)<persistence").expect("valid go-enry heuristic pattern"));
static RE_142: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)^[\t\n\f\r ]*(ROWS|COLUMNS)[\t\n\f\r ]*$")
        .expect("valid go-enry heuristic pattern")
});
static RE_143: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[.'][A-Za-z]{2}([\t\n\f\r ]|$)").expect("valid go-enry heuristic pattern")
});
static RE_144: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)/\*").expect("valid go-enry heuristic pattern"));
static RE_145: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[\t\n\f\r ]*\.(?:include[\t\n\f\r ]|globa?l[\t\n\f\r ]|[A-Za-z][_A-Za-z0-9]*:)",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_146: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^cplusplus\(?[[^\t\n\f\r ]]*\)?[\t\n\f\r ]*\{?\{?|^namespace[\t\n\f\r ]+([^.\t\n\f\r ]*\.)*[^.\t\n\f\r ]*;|^struct[\t\n\f\r ]+[[^\t\n\f\r ]]+|^message[\t\n\f\r ]+[[^\t\n\f\r ]]+(extends )?[[^\t\n\f\r ]]*[\t\n\f\r ]*|^packet[\t\n\f\r ]+[[^\t\n\f\r ]]+|^class[\t\n\f\r ]+[[^\t\n\f\r ]]+(extends )?[[^\t\n\f\r ]]*[\t\n\f\r ]*|^enum[\t\n\f\r ]+[[^\t\n\f\r ]]+|^import ([^.\t\n\f\r ]*\.)*[^.\t\n\f\r ]*;").expect("valid go-enry heuristic pattern")
});
static RE_147: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[.']").expect("valid go-enry heuristic pattern"));
static RE_148: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(module|namespace|using)[\t\n\f\r ]")
        .expect("valid go-enry heuristic pattern")
});
static RE_149: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*<\?xml[\t\n\f\r ]+version")
        .expect("valid go-enry heuristic pattern")
});
static RE_150: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^let(?:[\t\n\f\r ]rec)?(?:[\t\n\f\r ][a-zA-Z_][a-zA-Z0-9_]*)?|^import[\t\n\f\r ]"[^"]+"[\t\n\f\r ]+as[\t\n\f\r ]|std\.[a-zA-Z_][a-zA-Z0-9_]*\."#).expect("valid go-enry heuristic pattern")
});
static RE_151: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)THE_TITLE").expect("valid go-enry heuristic pattern"));
static RE_152: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^load "|^begin$|[0-9]\.$|^;"#).expect("valid go-enry heuristic pattern")
});
static RE_153: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(b|g)[0-9]+ ").expect("valid go-enry heuristic pattern"));
static RE_154: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\.").expect("valid go-enry heuristic pattern"));
static RE_155: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(import|export|module|def|let|let-env) ")
        .expect("valid go-enry heuristic pattern")
});
static RE_156: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?:^|<)[\t\n\f\r ]*[A-Za-z0-9_]+[\t\n\f\r ]*=[\t\n\f\r ]*<")
        .expect("valid go-enry heuristic pattern")
});
static RE_157: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)package[\t\n\f\r ]+[0-9A-Za-z_]+|(?-u:\b)(?:im|ex)port[\t\n\f\r ]*"[0-9A-Za-z_:./]+"|[0-9A-Za-z_]+[\t\n\f\r ]*::[\t\n\f\r ]*(?:proc|struct)[\t\n\f\r ]*\(|^[\t\n\f\r ]*//[\t\n\f\r ]"#).expect("valid go-enry heuristic pattern")
});
static RE_158: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^s?plot(?-u:\b)|^set[\t\n\f\r ]+(term|terminal|out|output|[xy]tics|[xy]label|[xy]range|style)(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_159: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i)(?-u:\b)DEFINE[\t\n\f\r ]+(?:VARIABLE|TEMP-TABLE|BUFFER|QUERY|INPUT[\t\n\f\r ]+PARAMETER|OUTPUT[\t\n\f\r ]+PARAMETER)(?-u:\b)|(?i)(?-u:\b)END(?:[\t\n\f\r ]+(?:PROCEDURE|FUNCTION|DO|FOR[\t\n\f\r ]+EACH))?\.").expect("valid go-enry heuristic pattern")
});
static RE_160: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)<\?[^h]").expect("valid go-enry heuristic pattern"));
static RE_161: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(module|import|amends|extends|local|const|fixed|abstract|open|class|typealias|@[0-9A-Za-z_]+)(?-u:\b)|^[\t\n\f\r ]*[a-zA-Z0-9_$]+[\t\n\f\r ]*(=|\{|:)|^[\t\n\f\r ]*`[^`]+`[\t\n\f\r ]*(=|\{|:)|for[\t\n\f\r ]*\(|when[\t\n\f\r ]*\(").expect("valid go-enry heuristic pattern")
});
static RE_162: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[^#]*:-").expect("valid go-enry heuristic pattern"));
static RE_163: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*use[\t\n\f\r ]+v6(?-u:\b)")
        .expect("valid go-enry heuristic pattern")
});
static RE_164: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)use[\t\n\f\r ]+(?:strict(?-u:\b)|v?5(?-u:\b))|^[\t\n\f\r ]*use[\t\n\f\r ]+(?:constant|overload)(?-u:\b)|^[\t\n\f\r ]*(?:\*|(?:our[\t\n\f\r ]*)?@)EXPORT[\t\n\f\r ]*=|^[\t\n\f\r ]*package[\t\n\f\r ]+[^[^0-9A-Za-z_]0-9][0-9A-Za-z_]*(?:::[0-9A-Za-z_]+)*[\t\n\f\r ]*(?:[;{]|[\t\n\f\r ]v?[0-9])|[\t\n\f\r $][^[^0-9A-Za-z_]0-9][0-9A-Za-z_]*(?::[0-9A-Za-z_]+)*->[a-zA-Z_\[({]").expect("valid go-enry heuristic pattern")
});
static RE_165: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?:use[\t\n\f\r ]+v6(?-u:\b)|(?-u:\b)module(?-u:\b)|(?-u:\b)(?:my[\t\n\f\r ]+)?class(?-u:\b))").expect("valid go-enry heuristic pattern")
});
static RE_166: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[\t\n\f\r ]*(?:<\?xml[\t\n\f\r ]|<!DOCTYPE[\t\n\f\r ]+plist|<plist(?:[\t\n\f\r ]+version[\t\n\f\r ]*=[\t\n\f\r ]*["'][0-9]+(?:\.[0-9]+)?["'])?[\t\n\f\r ]*>[\t\n\f\r ]*$)"#).expect("valid go-enry heuristic pattern")
});
static RE_167: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[\t\n\f\r ]*:-").expect("valid go-enry heuristic pattern"));
static RE_168: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*/\* XPM \*/").expect("valid go-enry heuristic pattern")
});
static RE_169: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r \&\&\[\^\x{D}\x{A}]]*=(comment|begin pod|begin para|item[0-9]+)")
        .expect("valid go-enry heuristic pattern")
});
static RE_170: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*end[.;]").expect("valid go-enry heuristic pattern")
});
static RE_171: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]+=>[\t\n\f\r ]")
        .expect("valid go-enry heuristic pattern")
});
static RE_172: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^-(include(?-u:\b).*\.pro$|keep(?-u:\b)|keepclassmembers(?-u:\b)|keepattributes(?-u:\b))").expect("valid go-enry heuristic pattern")
});
static RE_173: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[^\[#]+:-").expect("valid go-enry heuristic pattern"));
static RE_174: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)last_client=").expect("valid go-enry heuristic pattern"));
static RE_175: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)HEADERS").expect("valid go-enry heuristic pattern"));
static RE_176: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)SOURCES").expect("valid go-enry heuristic pattern"));
static RE_177: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?i:function|pro|compile_opt) [0-9A-Za-z_][ 0-9A-Za-z_,:]*$")
        .expect("valid go-enry heuristic pattern")
});
static RE_178: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[^#!;][^=]*=").expect("valid go-enry heuristic pattern"));
static RE_179: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[;\[]").expect("valid go-enry heuristic pattern"));
static RE_180: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[#!]").expect("valid go-enry heuristic pattern"));
static RE_181: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[^#!][^:]*:").expect("valid go-enry heuristic pattern"));
static RE_182: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)((?i:[A-Z.][0-9A-Za-z_.]*:\{)|^\\(cd?|d|l|p|ts?) )")
        .expect("valid go-enry heuristic pattern")
});
static RE_183: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:SELECT[\t\n\f\r ]+[0-9A-Za-z_*,]+[\t\n\f\r ]+FROM|(CREATE|ALTER|DROP)[\t\n\f\r ](DATABASE|SCHEMA|TABLE))").expect("valid go-enry heuristic pattern")
});
static RE_184: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^((/{2,3})?[\t\n\f\r ]*(namespace|operation)(?-u:\b))")
        .expect("valid go-enry heuristic pattern")
});
static RE_185: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)([0-9A-Za-z_]+\.prototype\.[0-9A-Za-z_]+|===|(?-u:\b)var(?-u:\b))")
        .expect("valid go-enry heuristic pattern")
});
static RE_186: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:(?-u:\b)Rebol(?-u:\b))").expect("valid go-enry heuristic pattern")
});
static RE_187: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)(#include[\t\n\f\r ]+["<](Types\.r|Carbon/Carbon\.r)[">])|((resource|data|type)[\t\n\f\r ]+'[A-Za-z0-9]{4}'[\t\n\f\r ]+((\(.*\)[\t\n\f\r ]+){0,1})\{)"#).expect("valid go-enry heuristic pattern")
});
static RE_188: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)<-|^[\t\n\f\r ]*#").expect("valid go-enry heuristic pattern")
});
static RE_189: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*module[\t\n\f\r ]+type[\t\n\f\r ]|^[\t\n\f\r ]*(?:include|open)[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*;[\t\n\f\r ]*$|^[\t\n\f\r ]*let[\t\n\f\r ]+(?:module[\t\n\f\r ][0-9A-Za-z_]+[\t\n\f\r ]*=[\t\n\f\r ]*\{|[0-9A-Za-z_]+:[\t\n\f\r ]+.*=.*;[\t\n\f\r ]*$)").expect("valid go-enry heuristic pattern")
});
static RE_190: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*#(?:(?:if|ifdef|define|pragma)[\t\n\f\r ]+[0-9A-Za-z_]|[\t\n\f\r ]*include[\t\n\f\r ]+<[^>]+>)|^[\t\n\f\r ]*template[\t\n\f\r ]*<").expect("valid go-enry heuristic pattern")
});
static RE_191: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(let|module|type)[\t\n\f\r ]+[0-9A-Za-z_]*[\t\n\f\r ]+=[\t\n\f\r ]+|^[\t\n\f\r ]*(?:include|open)[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_192: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\*{3} (Settings|Variables|Keywords) \*{3}$")
        .expect("valid go-enry heuristic pattern")
});
static RE_193: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^\.!|^\x{C}|\x{C}$|^\.end lit(?:eral)?(?-u:\b)|^\.[a-zA-Z].*?;\.[a-zA-Z](?:[; \x{9}])|\^\*[^\t\n\f\r *][^*]*\\\*(?:$|[\t\n\f\r ])|^\.c;[ \x{9}]*[0-9A-Za-z_]+)").expect("valid go-enry heuristic pattern")
});
static RE_194: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\.\\" "#).expect("valid go-enry heuristic pattern"));
static RE_195: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(import|from|class|def)[\t\n\f\r ]").expect("valid go-enry heuristic pattern")
});
static RE_196: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(use |fn |mod |pub |macro_rules|impl|#!?\[)")
        .expect("valid go-enry heuristic pattern")
});
static RE_197: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:mov[lq]?)[\t\n\f\r ]+[%$]").expect("valid go-enry heuristic pattern")
});
static RE_198: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:mov)[\t\n\f\r ]+[^\t\n\f\r %]{2,},")
        .expect("valid go-enry heuristic pattern")
});
static RE_199: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:\^(this|super)\.|^[\t\n\f\r ]*~[0-9A-Za-z_]+[\t\n\f\r ]*=\.)")
        .expect("valid go-enry heuristic pattern")
});
static RE_200: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(^[\t\n\f\r ]*import (scala|java)\.|^[\t\n\f\r ]*class(?-u:\b))")
        .expect("valid go-enry heuristic pattern")
});
static RE_201: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)(?i:\^(this|super)\.|^[\t\n\f\r ]*(~[0-9A-Za-z_]+[\t\n\f\r ]*=\.|SynthDef(?-u:\b)))",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_202: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^#+[\t\n\f\r ]+(NAME|SYNOPSIS|DESCRIPTION)")
        .expect("valid go-enry heuristic pattern")
});
static RE_203: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\(#[0-9A-Za-z_\-]+[!?]|(?:[)\]][\t\n\f\r ]*[*+?](?:[\t\n\f\r ]|$))|(?:^[\t\n\f\r ]*[0-9A-Za-z_]+:[\t\n\f\r ]*[(\["])|\(#(?:set!|(?:not-)?(?:any-of|match)\?)|@[0-9A-Za-z_.\-]+(?:\)[\t\n\f\r ]|$)"#).expect("valid go-enry heuristic pattern")
});
static RE_204: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?:'[(*#]|[0-9A-Za-z_]->[0-9A-Za-z_]|\.\.\.[\t\n\f\r )]|\([+\-:<>/=\~)]|~>|[#`]\(|#:[0-9A-Za-z_])|^[\t\n\f\r ]*\((?:define\*?|import|library|lambda)").expect("valid go-enry heuristic pattern")
});
static RE_205: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)pragma[\t\n\f\r ]+solidity(?-u:\b)|(?-u:\b)(?:abstract[\t\n\f\r ]+)?contract[\t\n\f\r ]+[a-zA-Z$_][a-zA-Z0-9$_]*(?:[\t\n\f\r ]+is[\t\n\f\r ]+(?:[a-zA-Z0-9$_][^{]*?)?)?[\t\n\f\r ]*\{").expect("valid go-enry heuristic pattern")
});
static RE_206: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^\\i(?-u:\b)|AS[\t\n\f\r ]+\$\$|LANGUAGE[\t\n\f\r ]+'?plpgsql'?|BEGIN([\t\n\f\r ]+WORK)?[\t\n\f\r ]*;)").expect("valid go-enry heuristic pattern")
});
static RE_207: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:ALTER[\t\n\f\r ]+MODULE|MODE[\t\n\f\r ]+DB2SQL|(?-u:\b)SYS(CAT|PROC)\.|ASSOCIATE[\t\n\f\r ]+RESULT[\t\n\f\r ]+SET|(?-u:\b)END![\t\n\f\r ]*$)").expect("valid go-enry heuristic pattern")
});
static RE_208: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:\$\$PLSQL_|XMLTYPE|systimestamp|\.nextval|CONNECT[\t\n\f\r ]+BY|AUTHID[\t\n\f\r ]+(DEFINER|CURRENT_USER)|constructor[^0-9A-Za-z_]+function)").expect("valid go-enry heuristic pattern")
});
static RE_209: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^[\t\n\f\r ]*GO(?-u:\b)|BEGIN([\t\n\f\r ]+TRY|[\t\n\f\r ]+CATCH)|OUTPUT[\t\n\f\r ]+INSERTED|DECLARE[\t\n\f\r ]+@|\[dbo\])").expect("valid go-enry heuristic pattern")
});
static RE_210: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([0-9]{2}:[0-9]{2}:[0-9]{2},[0-9]{3})[\t\n\f\r ]*(-->)[\t\n\f\r ]*([0-9]{2}:[0-9]{2}:[0-9]{2},[0-9]{3})$").expect("valid go-enry heuristic pattern")
});
static RE_211: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\$[0-9A-Za-z_]+[($]|.![\t\n\f\r ]*.+?[\t\n\f\r ]*!.|<![\t\n\f\r ]*.+?[\t\n\f\r ]*!>|\[![\t\n\f\r ]*.+?[\t\n\f\r ]*!\]|\{![\t\n\f\r ]*.+?[\t\n\f\r ]*!\}").expect("valid go-enry heuristic pattern")
});
static RE_212: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\A[\t\n\f\r ]*[\[{(\^"'0-9A-Za-z_#]|[a-zA-Z_][0-9A-Za-z_]*[\t\n\f\r ]*:=[\t\n\f\r ]*[a-zA-Z_][0-9A-Za-z_]*|class[\t\n\f\r ]*>>[\t\n\f\r ]*[a-zA-Z_][0-9A-Za-z_]*|^[a-zA-Z_][0-9A-Za-z_]*[\t\n\f\r ]+[a-zA-Z_][0-9A-Za-z_]*:|^Class[\t\n\f\r ]*\{|if(?:True|False):[\t\n\f\r ]*\["#).expect("valid go-enry heuristic pattern")
});
static RE_213: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^loop_[\t\n\f\r ]*$").expect("valid go-enry heuristic pattern")
});
static RE_214: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\A[\t\n\f\r ]*solid(?:$|[\t\n\f\r ])[\t\n\f\r [^\t\n\f\r ]]*^endsolid(?:$|[\t\n\f\r ])").expect("valid go-enry heuristic pattern")
});
static RE_215: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)\A(;|\*[^*]+$)").expect("valid go-enry heuristic pattern"));
static RE_216: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?:(?:abi|dep|fn|impl|mod|pub|trait)[\t\n\f\r ]|#\[)")
        .expect("valid go-enry heuristic pattern")
});
static RE_217: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*(?:use[\t\n\f\r ]+v6(?-u:\b)|(?-u:\b)module(?-u:\b)|(?-u:\b)my[\t\n\f\r ]+class(?-u:\b))").expect("valid go-enry heuristic pattern")
});
static RE_218: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[\t\n\f\r ]*%[ \x{9}]+|^[\t\n\f\r ]*var[\t\n\f\r ]+[0-9A-Za-z_]+([\t\n\f\r ]*:[\t\n\f\r ]*[0-9A-Za-z_]+)?[\t\n\f\r ]*:=[\t\n\f\r ]*[0-9A-Za-z_]+").expect("valid go-enry heuristic pattern")
});
static RE_219: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\A[\t\n\f\r ]*\{""#).expect("valid go-enry heuristic pattern")
});
static RE_220: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)<%[@!=\t\n\f\r ]?[\t\n\f\r ]*(taglib|tag|include|attribute|variable)[\t\n\f\r ]",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_221: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)--.*").expect("valid go-enry heuristic pattern"));
static RE_222: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)(local|function|end|record|interface|enum)(?-u:\b)")
        .expect("valid go-enry heuristic pattern")
});
static RE_223: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\\.{0,10}TLV_version").expect("valid go-enry heuristic pattern")
});
static RE_224: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^## |@no-lib-strip@").expect("valid go-enry heuristic pattern")
});
static RE_225: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\\(contentsline|defcounter|beamer|boolfalse)")
        .expect("valid go-enry heuristic pattern")
});
static RE_226: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\{\{-?[\t\n\f\r ]*(`?"\\?"?|/\*[\t\n\f\r ]|[0-9A-Za-z_]*)(?-u:\b)"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_227: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)<TS(?-u:\b)").expect("valid go-enry heuristic pattern"));
static RE_228: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^(import|using|namespace|interface|op|model|scalar|alias|union|enum)[\t\n\f\r ]",
    )
    .expect("valid go-enry heuristic pattern")
});
static RE_229: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(NAME|TYPE|DIMENSION|EDGE_WEIGHT_TYPE|EDGE_WEIGHT_FORMAT)[\t\n\f\r ]*:")
        .expect("valid go-enry heuristic pattern")
});
static RE_230: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)gap> ").expect("valid go-enry heuristic pattern"));
static RE_231: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?i:^[\t\n\f\r ]*<\?xml[\t\n\f\r ]+version)")
        .expect("valid go-enry heuristic pattern")
});
static RE_232: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^#(import|show|let|set)").expect("valid go-enry heuristic pattern")
});
static RE_233: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\[InternetShortcut\](?:\x{D}?\x{A}|\x{D})([^\t\n\f\r \[][^\x{D}\x{A}]*(?:\x{D}?\x{A}|\x{D})){0,20}URL=").expect("valid go-enry heuristic pattern")
});
static RE_234: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?:^|[\t\n\f\r ])(?:Proof|Qed)\.(?:$|[\t\n\f\r ])|(?:^|[\t\n\f\r ])Require[ \x{9}]+(Import|Export)[\t\n\f\r ]").expect("valid go-enry heuristic pattern")
});
static RE_235: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \x{9}]*module[\t\n\f\r ]+[^\t\n\f\r ()]+[\t\n\f\r ]*\#?\(|^[ \x{9}]*`(?:define|ifdef|ifndef|include|timescale|pragma)|^[ \x{9}]*always[ \x{9}]*@|^[ \x{9}]*initial[ \x{9}]*(begin|@)").expect("valid go-enry heuristic pattern")
});
static RE_236: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\$(?:if|else)[ \x{9}]|^[ \x{9}]*fn[\t\n\f\r ]+[^\t\n\f\r ()]+\(.*?\).*?\{|^[ \x{9}]*for[\t\n\f\r ]*\{").expect("valid go-enry heuristic pattern")
});
static RE_237: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^UseVimball").expect("valid go-enry heuristic pattern"));
static RE_238: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\A##fileformat=VCF").expect("valid go-enry heuristic pattern")
});
static RE_239: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)\ABEGIN:VCARD").expect("valid go-enry heuristic pattern"));
static RE_240: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)&ANALYZE-SUSPEND _UIB-CODE-BLOCK _CUSTOM _DEFINITIONS")
        .expect("valid go-enry heuristic pattern")
});
static RE_241: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^@(<|[0-9A-Za-z_]+\.)").expect("valid go-enry heuristic pattern")
});
static RE_242: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^xof 030(2|3)(?:txt|bin|tzip|bzip)(?-u:\b)")
        .expect("valid go-enry heuristic pattern")
});
static RE_243: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(?-u:\b)(program|version)[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]*\{|(?-u:\b)union[\t\n\f\r ]+[0-9A-Za-z_]+[\t\n\f\r ]+switch[\t\n\f\r ]*\(").expect("valid go-enry heuristic pattern")
});
static RE_244: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^%(end|ctor|hook|group)(?-u:\b)").expect("valid go-enry heuristic pattern")
});
static RE_245: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)OUTPUT_ARCH\(|OUTPUT_FORMAT\(|SECTIONS")
        .expect("valid go-enry heuristic pattern")
});
static RE_246: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\x{9}+.*?[^\t\n\f\r :].*?:").expect("valid go-enry heuristic pattern")
});
static RE_247: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)swagger:[\t\n\f\r ]?'?"?2.[0-9.]+'?"?"#)
        .expect("valid go-enry heuristic pattern")
});
static RE_248: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)openapi:[\t\n\f\r ]?'?"?3.[0-9.]+'?"?"#)
        .expect("valid go-enry heuristic pattern")
});

static NESTED_1: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_2: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_3: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_4: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_1),
    Matcher::Heuristic(&NESTED_2),
    Matcher::Heuristic(&NESTED_3),
];
static NESTED_5: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_6: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_7: [Matcher; 2] = [Matcher::Heuristic(&NESTED_5), Matcher::Heuristic(&NESTED_6)];
static RULES_8: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_4)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_7)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_9: Heuristics = Heuristics::new(&RULES_8);
static NESTED_10: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_11: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_12: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_13: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_10),
    Matcher::Heuristic(&NESTED_11),
    Matcher::Heuristic(&NESTED_12),
];
static NESTED_14: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_15: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_16: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_14),
    Matcher::Heuristic(&NESTED_15),
];
static RULES_17: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_13)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_16)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_18: Heuristics = Heuristics::new(&RULES_17);
static NESTED_19: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_20: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_21: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_22: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_19),
    Matcher::Heuristic(&NESTED_20),
    Matcher::Heuristic(&NESTED_21),
];
static NESTED_23: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_24: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_25: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_23),
    Matcher::Heuristic(&NESTED_24),
];
static RULES_26: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_22)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_25)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_27: Heuristics = Heuristics::new(&RULES_26);
static NESTED_28: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_29: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_30: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_31: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_28),
    Matcher::Heuristic(&NESTED_29),
    Matcher::Heuristic(&NESTED_30),
];
static NESTED_32: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_33: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_34: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_32),
    Matcher::Heuristic(&NESTED_33),
];
static RULES_35: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_31)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_34)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_36: Heuristics = Heuristics::new(&RULES_35);
static NESTED_37: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_38: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_39: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_40: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_37),
    Matcher::Heuristic(&NESTED_38),
    Matcher::Heuristic(&NESTED_39),
];
static NESTED_41: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_42: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_43: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_41),
    Matcher::Heuristic(&NESTED_42),
];
static RULES_44: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_40)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_43)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_45: Heuristics = Heuristics::new(&RULES_44);
static NESTED_46: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_47: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_48: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_49: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_46),
    Matcher::Heuristic(&NESTED_47),
    Matcher::Heuristic(&NESTED_48),
];
static NESTED_50: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_51: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_52: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_50),
    Matcher::Heuristic(&NESTED_51),
];
static RULES_53: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_49)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_52)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_54: Heuristics = Heuristics::new(&RULES_53);
static NESTED_55: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_56: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_57: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_58: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_55),
    Matcher::Heuristic(&NESTED_56),
    Matcher::Heuristic(&NESTED_57),
];
static NESTED_59: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_60: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_61: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_59),
    Matcher::Heuristic(&NESTED_60),
];
static RULES_62: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_58)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_61)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_63: Heuristics = Heuristics::new(&RULES_62);
static NESTED_64: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_65: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_66: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_67: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_64),
    Matcher::Heuristic(&NESTED_65),
    Matcher::Heuristic(&NESTED_66),
];
static NESTED_68: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_69: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_70: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_68),
    Matcher::Heuristic(&NESTED_69),
];
static RULES_71: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_67)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_70)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_72: Heuristics = Heuristics::new(&RULES_71);
static NESTED_73: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_74: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_75: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_76: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_73),
    Matcher::Heuristic(&NESTED_74),
    Matcher::Heuristic(&NESTED_75),
];
static NESTED_77: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_78: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_79: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_77),
    Matcher::Heuristic(&NESTED_78),
];
static RULES_80: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_76)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_79)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_81: Heuristics = Heuristics::new(&RULES_80);
static NESTED_82: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_83: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_84: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_85: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_82),
    Matcher::Heuristic(&NESTED_83),
    Matcher::Heuristic(&NESTED_84),
];
static NESTED_86: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_87: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_88: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_86),
    Matcher::Heuristic(&NESTED_87),
];
static RULES_89: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_85)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_88)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_90: Heuristics = Heuristics::new(&RULES_89);
static NESTED_91: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_92: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_93: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_94: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_91),
    Matcher::Heuristic(&NESTED_92),
    Matcher::Heuristic(&NESTED_93),
];
static NESTED_95: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_96: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_97: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_95),
    Matcher::Heuristic(&NESTED_96),
];
static RULES_98: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_94)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_97)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_99: Heuristics = Heuristics::new(&RULES_98);
static NESTED_100: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_101: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_102: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_103: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_100),
    Matcher::Heuristic(&NESTED_101),
    Matcher::Heuristic(&NESTED_102),
];
static NESTED_104: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_105: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_106: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_104),
    Matcher::Heuristic(&NESTED_105),
];
static RULES_107: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_103)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_106)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_108: Heuristics = Heuristics::new(&RULES_107);
static NESTED_109: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_110: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_111: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_112: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_109),
    Matcher::Heuristic(&NESTED_110),
    Matcher::Heuristic(&NESTED_111),
];
static NESTED_113: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_114: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_115: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_113),
    Matcher::Heuristic(&NESTED_114),
];
static RULES_116: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_112)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_115)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_117: Heuristics = Heuristics::new(&RULES_116);
static NESTED_118: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_119: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_120: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_121: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_118),
    Matcher::Heuristic(&NESTED_119),
    Matcher::Heuristic(&NESTED_120),
];
static NESTED_122: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_123: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_124: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_122),
    Matcher::Heuristic(&NESTED_123),
];
static RULES_125: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_121)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_124)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_126: Heuristics = Heuristics::new(&RULES_125);
static NESTED_127: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_128: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_129: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_130: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_127),
    Matcher::Heuristic(&NESTED_128),
    Matcher::Heuristic(&NESTED_129),
];
static NESTED_131: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_132: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_133: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_131),
    Matcher::Heuristic(&NESTED_132),
];
static RULES_134: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_130)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_133)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_135: Heuristics = Heuristics::new(&RULES_134);
static NESTED_136: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_137: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_138: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_139: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_136),
    Matcher::Heuristic(&NESTED_137),
    Matcher::Heuristic(&NESTED_138),
];
static NESTED_140: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_141: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_142: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_140),
    Matcher::Heuristic(&NESTED_141),
];
static RULES_143: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_139)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_142)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_144: Heuristics = Heuristics::new(&RULES_143);
static NESTED_145: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_146: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_147: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_148: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_145),
    Matcher::Heuristic(&NESTED_146),
    Matcher::Heuristic(&NESTED_147),
];
static NESTED_149: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_150: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_151: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_149),
    Matcher::Heuristic(&NESTED_150),
];
static RULES_152: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_148)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_151)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_153: Heuristics = Heuristics::new(&RULES_152);
static NESTED_154: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_155: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_156: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_157: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_154),
    Matcher::Heuristic(&NESTED_155),
    Matcher::Heuristic(&NESTED_156),
];
static NESTED_158: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_159: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_160: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_158),
    Matcher::Heuristic(&NESTED_159),
];
static RULES_161: [Heuristic; 4] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_157)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_160)),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_5))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_162: Heuristics = Heuristics::new(&RULES_161);
static NESTED_163: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_6)));
static NESTED_164: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_7)));
static NOT_166: [Matcher; 1] = [Matcher::Regex(&RE_8)];
static NESTED_165: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_166));
static AND_167: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_163),
    Matcher::Heuristic(&NESTED_164),
    Matcher::Heuristic(&NESTED_165),
];
static RULES_168: [Heuristic; 1] = [Heuristic::new(&["ROS Interface"], Rule::And(&AND_167))];
static HEURISTICS_169: Heuristics = Heuristics::new(&RULES_168);
static NESTED_170: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_9)));
static AND_171: [Matcher; 1] = [Matcher::Heuristic(&NESTED_170)];
static RULES_172: [Heuristic; 2] = [
    Heuristic::new(&["AL"], Rule::And(&AND_171)),
    Heuristic::new(&["Perl"], Rule::Always),
];
static HEURISTICS_173: Heuristics = Heuristics::new(&RULES_172);
static RULES_174: [Heuristic; 1] = [Heuristic::new(&["ALGOL"], Rule::Or(Matcher::Regex(&RE_10)))];
static HEURISTICS_175: Heuristics = Heuristics::new(&RULES_174);
static RULES_176: [Heuristic; 1] = [Heuristic::new(
    &["Erlang"],
    Rule::Or(Matcher::Regex(&RE_11)),
)];
static HEURISTICS_177: Heuristics = Heuristics::new(&RULES_176);
static RULES_178: [Heuristic; 1] = [Heuristic::new(
    &["ActionScript"],
    Rule::Or(Matcher::Regex(&RE_12)),
)];
static HEURISTICS_179: Heuristics = Heuristics::new(&RULES_178);
static RULES_180: [Heuristic; 3] = [
    Heuristic::new(&["Public Key"], Rule::Or(Matcher::Regex(&RE_13))),
    Heuristic::new(&["AsciiDoc"], Rule::Or(Matcher::Regex(&RE_14))),
    Heuristic::new(&["AGS Script"], Rule::Or(Matcher::Regex(&RE_15))),
];
static HEURISTICS_181: Heuristics = Heuristics::new(&RULES_180);
static RULES_182: [Heuristic; 2] = [
    Heuristic::new(&["Assembly"], Rule::Or(Matcher::Regex(&RE_16))),
    Heuristic::new(&["Motorola 68K Assembly"], Rule::Or(Matcher::Regex(&RE_17))),
];
static HEURISTICS_183: Heuristics = Heuristics::new(&RULES_182);
static RULES_184: [Heuristic; 2] = [
    Heuristic::new(&["LTspice Symbol"], Rule::Or(Matcher::Regex(&RE_18))),
    Heuristic::new(&["Asymptote"], Rule::Always),
];
static HEURISTICS_185: Heuristics = Heuristics::new(&RULES_184);
static NESTED_186: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_21)));
static NOT_188: [Matcher; 1] = [Matcher::Regex(&RE_22)];
static NESTED_187: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_188));
static AND_189: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_186),
    Matcher::Heuristic(&NESTED_187),
];
static RULES_190: [Heuristic; 7] = [
    Heuristic::new(&["B4X"], Rule::Or(Matcher::Regex(&RE_19))),
    Heuristic::new(&["FreeBASIC"], Rule::Or(Matcher::Regex(&RE_20))),
    Heuristic::new(&["FreeBASIC"], Rule::And(&AND_189)),
    Heuristic::new(&["BASIC"], Rule::Or(Matcher::Regex(&RE_23))),
    Heuristic::new(&["QuickBASIC"], Rule::Or(Matcher::Regex(&RE_24))),
    Heuristic::new(&["VBA"], Rule::Or(Matcher::Regex(&RE_25))),
    Heuristic::new(&["Visual Basic 6.0"], Rule::Or(Matcher::Regex(&RE_26))),
];
static HEURISTICS_191: Heuristics = Heuristics::new(&RULES_190);
static RULES_192: [Heuristic; 3] = [
    Heuristic::new(&["BlitzBasic"], Rule::Or(Matcher::Regex(&RE_27))),
    Heuristic::new(&["BitBake"], Rule::Or(Matcher::Regex(&RE_28))),
    Heuristic::new(&["Clojure"], Rule::Or(Matcher::Regex(&RE_29))),
];
static HEURISTICS_193: Heuristics = Heuristics::new(&RULES_192);
static RULES_194: [Heuristic; 3] = [
    Heuristic::new(&["Beef"], Rule::Or(Matcher::Regex(&RE_30))),
    Heuristic::new(&["HyPhy"], Rule::Or(Matcher::Regex(&RE_31))),
    Heuristic::new(&["Brainfuck"], Rule::Or(Matcher::Regex(&RE_32))),
];
static HEURISTICS_195: Heuristics = Heuristics::new(&RULES_194);
static NESTED_196: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_21)));
static NOT_198: [Matcher; 1] = [Matcher::Regex(&RE_22)];
static NESTED_197: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_198));
static AND_199: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_196),
    Matcher::Heuristic(&NESTED_197),
];
static RULES_200: [Heuristic; 3] = [
    Heuristic::new(&["FreeBASIC"], Rule::Or(Matcher::Regex(&RE_20))),
    Heuristic::new(&["FreeBASIC"], Rule::And(&AND_199)),
    Heuristic::new(&["QuickBASIC"], Rule::Or(Matcher::Regex(&RE_24))),
];
static HEURISTICS_201: Heuristics = Heuristics::new(&RULES_200);
static RULES_202: [Heuristic; 3] = [
    Heuristic::new(&["Bikeshed"], Rule::Or(Matcher::Regex(&RE_33))),
    Heuristic::new(&["BrighterScript"], Rule::Or(Matcher::Regex(&RE_34))),
    Heuristic::new(&["Bluespec BH"], Rule::Or(Matcher::Regex(&RE_35))),
];
static HEURISTICS_203: Heuristics = Heuristics::new(&RULES_202);
static RULES_204: [Heuristic; 2] = [
    Heuristic::new(&["BibTeX Style"], Rule::Or(Matcher::Regex(&RE_36))),
    Heuristic::new(&["BuildStream"], Rule::Always),
];
static HEURISTICS_205: Heuristics = Heuristics::new(&RULES_204);
static RULES_206: [Heuristic; 1] = [Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_37)))];
static HEURISTICS_207: Heuristics = Heuristics::new(&RULES_206);
static RULES_208: [Heuristic; 2] = [
    Heuristic::new(&["Cairo Zero"], Rule::Or(Matcher::Regex(&RE_38))),
    Heuristic::new(&["Cairo"], Rule::Always),
];
static HEURISTICS_209: Heuristics = Heuristics::new(&RULES_208);
static RULES_210: [Heuristic; 1] = [Heuristic::new(&["xBase"], Rule::Or(Matcher::Regex(&RE_39)))];
static HEURISTICS_211: Heuristics = Heuristics::new(&RULES_210);
static RULES_212: [Heuristic; 3] = [
    Heuristic::new(&["Common Lisp"], Rule::Or(Matcher::Regex(&RE_40))),
    Heuristic::new(&["Cool"], Rule::Or(Matcher::Regex(&RE_41))),
    Heuristic::new(&["OpenCL"], Rule::Or(Matcher::Regex(&RE_42))),
];
static HEURISTICS_213: Heuristics = Heuristics::new(&RULES_212);
static NESTED_214: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_43)));
static NESTED_215: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_44)));
static AND_216: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_214),
    Matcher::Heuristic(&NESTED_215),
];
static RULES_217: [Heuristic; 5] = [
    Heuristic::new(&["Visual Basic 6.0"], Rule::And(&AND_216)),
    Heuristic::new(&["VBA"], Rule::Or(Matcher::Regex(&RE_43))),
    Heuristic::new(&["TeX"], Rule::Or(Matcher::Regex(&RE_45))),
    Heuristic::new(&["ObjectScript"], Rule::Or(Matcher::Regex(&RE_46))),
    Heuristic::new(&["OpenEdge ABL"], Rule::Or(Matcher::Regex(&RE_47))),
];
static HEURISTICS_218: Heuristics = Heuristics::new(&RULES_217);
static RULES_219: [Heuristic; 1] = [Heuristic::new(
    &["Gerber Image"],
    Rule::Or(Matcher::Regex(&RE_48)),
)];
static HEURISTICS_220: Heuristics = Heuristics::new(&RULES_219);
static RULES_221: [Heuristic; 2] = [
    Heuristic::new(&["Smalltalk"], Rule::Or(Matcher::Regex(&RE_49))),
    Heuristic::new(&["C#"], Rule::Or(Matcher::Regex(&RE_50))),
];
static HEURISTICS_222: Heuristics = Heuristics::new(&RULES_221);
static RULES_223: [Heuristic; 1] = [Heuristic::new(&["GSC"], Rule::Or(Matcher::Regex(&RE_51)))];
static HEURISTICS_224: Heuristics = Heuristics::new(&RULES_223);
static RULES_225: [Heuristic; 2] = [
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_52))),
    Heuristic::new(&["Kusto"], Rule::Or(Matcher::Regex(&RE_53))),
];
static HEURISTICS_226: Heuristics = Heuristics::new(&RULES_225);
static RULES_227: [Heuristic; 3] = [
    Heuristic::new(&["D"], Rule::Or(Matcher::Regex(&RE_54))),
    Heuristic::new(&["DTrace"], Rule::Or(Matcher::Regex(&RE_55))),
    Heuristic::new(&["Makefile"], Rule::Or(Matcher::Regex(&RE_56))),
];
static HEURISTICS_228: Heuristics = Heuristics::new(&RULES_227);
static RULES_229: [Heuristic; 2] = [
    Heuristic::new(
        &["Microsoft Developer Studio Project"],
        Rule::Or(Matcher::Regex(&RE_57)),
    ),
    Heuristic::new(&["Faust"], Rule::Or(Matcher::Regex(&RE_58))),
];
static HEURISTICS_230: Heuristics = Heuristics::new(&RULES_229);
static RULES_231: [Heuristic; 3] = [
    Heuristic::new(&["E"], Rule::Or(Matcher::Regex(&RE_59))),
    Heuristic::new(&["Eiffel"], Rule::Or(Matcher::Regex(&RE_60))),
    Heuristic::new(&["Euphoria"], Rule::Or(Matcher::Regex(&RE_61))),
];
static HEURISTICS_232: Heuristics = Heuristics::new(&RULES_231);
static RULES_233: [Heuristic; 2] = [
    Heuristic::new(&["ECLiPSe"], Rule::Or(Matcher::Regex(&RE_62))),
    Heuristic::new(&["ECL"], Rule::Or(Matcher::Regex(&RE_63))),
];
static HEURISTICS_234: Heuristics = Heuristics::new(&RULES_233);
static RULES_235: [Heuristic; 2] = [
    Heuristic::new(&["Erlang"], Rule::Or(Matcher::Regex(&RE_64))),
    Heuristic::new(&["JavaScript"], Rule::Or(Matcher::Regex(&RE_65))),
];
static HEURISTICS_236: Heuristics = Heuristics::new(&RULES_235);
static RULES_237: [Heuristic; 2] = [
    Heuristic::new(&["Elixir"], Rule::Or(Matcher::Regex(&RE_66))),
    Heuristic::new(&["Euphoria"], Rule::Or(Matcher::Regex(&RE_61))),
];
static HEURISTICS_238: Heuristics = Heuristics::new(&RULES_237);
static RULES_239: [Heuristic; 3] = [
    Heuristic::new(&["Forth"], Rule::Or(Matcher::Regex(&RE_67))),
    Heuristic::new(&["Filebench WML"], Rule::Or(Matcher::Regex(&RE_68))),
    Heuristic::new(&["Fortran"], Rule::Or(Matcher::Regex(&RE_69))),
];
static HEURISTICS_240: Heuristics = Heuristics::new(&RULES_239);
static RULES_241: [Heuristic; 2] = [
    Heuristic::new(&["Forth"], Rule::Or(Matcher::Regex(&RE_67))),
    Heuristic::new(&["Fortran"], Rule::Or(Matcher::Regex(&RE_69))),
];
static HEURISTICS_242: Heuristics = Heuristics::new(&RULES_241);
static RULES_243: [Heuristic; 3] = [
    Heuristic::new(&["Forth"], Rule::Or(Matcher::Regex(&RE_70))),
    Heuristic::new(&["Frege"], Rule::Or(Matcher::Regex(&RE_71))),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_244: Heuristics = Heuristics::new(&RULES_243);
static NESTED_245: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_72)));
static NESTED_246: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_73)));
static AND_247: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_245),
    Matcher::Heuristic(&NESTED_246),
];
static NESTED_248: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_72)));
static NESTED_249: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_74)));
static AND_250: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_248),
    Matcher::Heuristic(&NESTED_249),
];
static RULES_251: [Heuristic; 3] = [
    Heuristic::new(&["VBA"], Rule::And(&AND_247)),
    Heuristic::new(&["Visual Basic 6.0"], Rule::And(&AND_250)),
    Heuristic::new(&["INI"], Rule::Or(Matcher::Regex(&RE_75))),
];
static HEURISTICS_252: Heuristics = Heuristics::new(&RULES_251);
static RULES_253: [Heuristic; 4] = [
    Heuristic::new(&["Forth"], Rule::Or(Matcher::Regex(&RE_76))),
    Heuristic::new(&["F#"], Rule::Or(Matcher::Regex(&RE_77))),
    Heuristic::new(&["GLSL"], Rule::Or(Matcher::Regex(&RE_78))),
    Heuristic::new(&["Filterscript"], Rule::Or(Matcher::Regex(&RE_79))),
];
static HEURISTICS_254: Heuristics = Heuristics::new(&RULES_253);
static RULES_255: [Heuristic; 2] = [
    Heuristic::new(&["FreeMarker"], Rule::Or(Matcher::Regex(&RE_80))),
    Heuristic::new(&["Fluent"], Rule::Or(Matcher::Regex(&RE_81))),
];
static HEURISTICS_256: Heuristics = Heuristics::new(&RULES_255);
static RULES_257: [Heuristic; 2] = [
    Heuristic::new(&["GAP"], Rule::Or(Matcher::Regex(&RE_82))),
    Heuristic::new(&["G-code"], Rule::Or(Matcher::Regex(&RE_83))),
];
static HEURISTICS_258: Heuristics = Heuristics::new(&RULES_257);
static RULES_259: [Heuristic; 2] = [
    Heuristic::new(&["GAP"], Rule::Or(Matcher::Regex(&RE_84))),
    Heuristic::new(&["GDScript"], Rule::Or(Matcher::Regex(&RE_85))),
];
static HEURISTICS_260: Heuristics = Heuristics::new(&RULES_259);
static RULES_261: [Heuristic; 4] = [
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_52))),
    Heuristic::new(
        &["Graph Modeling Language"],
        Rule::Or(Matcher::Regex(&RE_86)),
    ),
    Heuristic::new(&["Gerber Image"], Rule::Or(Matcher::Regex(&RE_87))),
    Heuristic::new(&["Game Maker Language"], Rule::Always),
];
static HEURISTICS_262: Heuristics = Heuristics::new(&RULES_261);
static RULES_263: [Heuristic; 3] = [
    Heuristic::new(&["GLSL"], Rule::Or(Matcher::Regex(&RE_88))),
    Heuristic::new(&["Gosu"], Rule::Or(Matcher::Regex(&RE_89))),
    Heuristic::new(&["Genie"], Rule::Or(Matcher::Regex(&RE_90))),
];
static HEURISTICS_264: Heuristics = Heuristics::new(&RULES_263);
static RULES_265: [Heuristic; 1] = [Heuristic::new(&["GSC"], Rule::Or(Matcher::Regex(&RE_51)))];
static HEURISTICS_266: Heuristics = Heuristics::new(&RULES_265);
static RULES_267: [Heuristic; 1] = [Heuristic::new(&["GSC"], Rule::Or(Matcher::Regex(&RE_51)))];
static HEURISTICS_268: Heuristics = Heuristics::new(&RULES_267);
static NOT_269: [Matcher; 1] = [Matcher::Regex(&RE_91)];
static RULES_270: [Heuristic; 2] = [
    Heuristic::new(&["Gerber Image"], Rule::Or(Matcher::Regex(&RE_91))),
    Heuristic::new(&["Glimmer TS"], Rule::Not(&NOT_269)),
];
static HEURISTICS_271: Heuristics = Heuristics::new(&RULES_270);
static RULES_272: [Heuristic; 3] = [
    Heuristic::new(&["Objective-C"], Rule::Or(Matcher::Regex(&RE_92))),
    Heuristic::new(&["C++"], Rule::Or(Matcher::Regex(&RE_93))),
    Heuristic::new(&["C"], Rule::Always),
];
static HEURISTICS_273: Heuristics = Heuristics::new(&RULES_272);
static RULES_274: [Heuristic; 1] = [Heuristic::new(&["Hack"], Rule::Or(Matcher::Regex(&RE_94)))];
static HEURISTICS_275: Heuristics = Heuristics::new(&RULES_274);
static RULES_276: [Heuristic; 2] = [
    Heuristic::new(&["Ecmarkup"], Rule::Or(Matcher::Regex(&RE_95))),
    Heuristic::new(&["HTML"], Rule::Always),
];
static HEURISTICS_277: Heuristics = Heuristics::new(&RULES_276);
static RULES_278: [Heuristic; 3] = [
    Heuristic::new(&["Motorola 68K Assembly"], Rule::Or(Matcher::Regex(&RE_17))),
    Heuristic::new(&["SWIG"], Rule::Or(Matcher::Regex(&RE_96))),
    Heuristic::new(&["Assembly"], Rule::Or(Matcher::Regex(&RE_97))),
];
static HEURISTICS_279: Heuristics = Heuristics::new(&RULES_278);
static RULES_280: [Heuristic; 2] = [
    Heuristic::new(&["JSON"], Rule::Or(Matcher::Regex(&RE_98))),
    Heuristic::new(&["Slice"], Rule::Always),
];
static HEURISTICS_281: Heuristics = Heuristics::new(&RULES_280);
static RULES_282: [Heuristic; 8] = [
    Heuristic::new(&["Motorola 68K Assembly"], Rule::Or(Matcher::Regex(&RE_17))),
    Heuristic::new(&["PHP"], Rule::Or(Matcher::Regex(&RE_99))),
    Heuristic::new(&["SourcePawn"], Rule::Or(Matcher::Regex(&RE_100))),
    Heuristic::new(&["NASL"], Rule::Or(Matcher::Regex(&RE_101))),
    Heuristic::new(&["POV-Ray SDL"], Rule::Or(Matcher::Regex(&RE_102))),
    Heuristic::new(&["Pascal"], Rule::Or(Matcher::Regex(&RE_103))),
    Heuristic::new(&["BitBake"], Rule::Or(Matcher::Regex(&RE_104))),
    Heuristic::new(&["Assembly"], Rule::Or(Matcher::Regex(&RE_105))),
];
static HEURISTICS_283: Heuristics = Heuristics::new(&RULES_282);
static RULES_284: [Heuristic; 3] = [
    Heuristic::new(&["OASv2-json"], Rule::Or(Matcher::Regex(&RE_106))),
    Heuristic::new(&["OASv3-json"], Rule::Or(Matcher::Regex(&RE_107))),
    Heuristic::new(&["JSON"], Rule::Always),
];
static HEURISTICS_285: Heuristics = Heuristics::new(&RULES_284);
static RULES_286: [Heuristic; 2] = [
    Heuristic::new(&["KCL"], Rule::Or(Matcher::Regex(&RE_108))),
    Heuristic::new(&["KFramework"], Rule::Or(Matcher::Regex(&RE_109))),
];
static HEURISTICS_287: Heuristics = Heuristics::new(&RULES_286);
static RULES_288: [Heuristic; 4] = [
    Heuristic::new(&["Common Lisp"], Rule::Or(Matcher::Regex(&RE_110))),
    Heuristic::new(&["Lex"], Rule::Or(Matcher::Regex(&RE_111))),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_112))),
    Heuristic::new(&["PicoLisp"], Rule::Or(Matcher::Regex(&RE_113))),
];
static HEURISTICS_289: Heuristics = Heuristics::new(&RULES_288);
static RULES_290: [Heuristic; 2] = [
    Heuristic::new(&["Lean"], Rule::Or(Matcher::Regex(&RE_114))),
    Heuristic::new(&["Lean 4"], Rule::Or(Matcher::Regex(&RE_115))),
];
static HEURISTICS_291: Heuristics = Heuristics::new(&RULES_290);
static RULES_292: [Heuristic; 2] = [
    Heuristic::new(&["Common Lisp"], Rule::Or(Matcher::Regex(&RE_40))),
    Heuristic::new(&["NewLisp"], Rule::Or(Matcher::Regex(&RE_116))),
];
static HEURISTICS_293: Heuristics = Heuristics::new(&RULES_292);
static RULES_294: [Heuristic; 3] = [
    Heuristic::new(&["Lambdapi"], Rule::Or(Matcher::Regex(&RE_117))),
    Heuristic::new(&["Linear Programming"], Rule::Or(Matcher::Regex(&RE_118))),
    Heuristic::new(
        &["Answer Set Programming"],
        Rule::Or(Matcher::Regex(&RE_119)),
    ),
];
static HEURISTICS_295: Heuristics = Heuristics::new(&RULES_294);
static RULES_296: [Heuristic; 2] = [
    Heuristic::new(&["LoomScript"], Rule::Or(Matcher::Regex(&RE_120))),
    Heuristic::new(&["LiveScript"], Rule::Always),
];
static HEURISTICS_297: Heuristics = Heuristics::new(&RULES_296);
static RULES_298: [Heuristic; 2] = [
    Heuristic::new(&["Common Lisp"], Rule::Or(Matcher::Regex(&RE_40))),
    Heuristic::new(&["NewLisp"], Rule::Or(Matcher::Regex(&RE_116))),
];
static HEURISTICS_299: Heuristics = Heuristics::new(&RULES_298);
static NESTED_300: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_123)));
static NESTED_301: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_124)));
static AND_302: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_300),
    Matcher::Heuristic(&NESTED_301),
];
static RULES_303: [Heuristic; 7] = [
    Heuristic::new(&["Objective-C"], Rule::Or(Matcher::Regex(&RE_92))),
    Heuristic::new(&["Mercury"], Rule::Or(Matcher::Regex(&RE_121))),
    Heuristic::new(&["MUF"], Rule::Or(Matcher::Regex(&RE_67))),
    Heuristic::new(&["M"], Rule::Or(Matcher::Regex(&RE_122))),
    Heuristic::new(&["Wolfram Language"], Rule::And(&AND_302)),
    Heuristic::new(&["MATLAB"], Rule::Or(Matcher::Regex(&RE_125))),
    Heuristic::new(&["Limbo"], Rule::Or(Matcher::Regex(&RE_126))),
];
static HEURISTICS_304: Heuristics = Heuristics::new(&RULES_303);
static RULES_305: [Heuristic; 2] = [
    Heuristic::new(&["M4Sugar"], Rule::Or(Matcher::Regex(&RE_127))),
    Heuristic::new(&["M4"], Rule::Always),
];
static HEURISTICS_306: Heuristics = Heuristics::new(&RULES_305);
static NESTED_307: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_308: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_309: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_310: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_307),
    Matcher::Heuristic(&NESTED_308),
    Matcher::Heuristic(&NESTED_309),
];
static NESTED_311: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_312: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_313: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_311),
    Matcher::Heuristic(&NESTED_312),
];
static RULES_314: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_310)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_313)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_315: Heuristics = Heuristics::new(&RULES_314);
static RULES_316: [Heuristic; 1] = [Heuristic::new(
    &["Unity3D Asset"],
    Rule::Or(Matcher::Regex(&RE_128)),
)];
static HEURISTICS_317: Heuristics = Heuristics::new(&RULES_316);
static RULES_318: [Heuristic; 3] = [
    Heuristic::new(&["Win32 Message File"], Rule::Or(Matcher::Regex(&RE_129))),
    Heuristic::new(&["M4"], Rule::Or(Matcher::Regex(&RE_130))),
    Heuristic::new(&["Monkey C"], Rule::Or(Matcher::Regex(&RE_131))),
];
static HEURISTICS_319: Heuristics = Heuristics::new(&RULES_318);
static RULES_320: [Heuristic; 3] = [
    Heuristic::new(&["Markdown"], Rule::Or(Matcher::Regex(&RE_132))),
    Heuristic::new(
        &["GCC Machine Description"],
        Rule::Or(Matcher::Regex(&RE_133)),
    ),
    Heuristic::new(&["Markdown"], Rule::Always),
];
static HEURISTICS_321: Heuristics = Heuristics::new(&RULES_320);
static NESTED_322: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_0)));
static NESTED_323: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_1)));
static NESTED_324: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_2)));
static AND_325: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_322),
    Matcher::Heuristic(&NESTED_323),
    Matcher::Heuristic(&NESTED_324),
];
static NESTED_326: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_3)));
static NESTED_327: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_4)));
static AND_328: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_326),
    Matcher::Heuristic(&NESTED_327),
];
static RULES_329: [Heuristic; 3] = [
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_325)),
    Heuristic::new(&["Roff Manpage"], Rule::And(&AND_328)),
    Heuristic::new(&["Roff"], Rule::Always),
];
static HEURISTICS_330: Heuristics = Heuristics::new(&RULES_329);
static RULES_331: [Heuristic; 2] = [
    Heuristic::new(&["OCaml"], Rule::Or(Matcher::Regex(&RE_134))),
    Heuristic::new(&["Standard ML"], Rule::Or(Matcher::Regex(&RE_135))),
];
static HEURISTICS_332: Heuristics = Heuristics::new(&RULES_331);
static RULES_333: [Heuristic; 4] = [
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_136))),
    Heuristic::new(&["NMODL"], Rule::Or(Matcher::Regex(&RE_137))),
    Heuristic::new(&["Modula-2"], Rule::Or(Matcher::Regex(&RE_138))),
    Heuristic::new(&["Linux Kernel Module", "AMPL"], Rule::Always),
];
static HEURISTICS_334: Heuristics = Heuristics::new(&RULES_333);
static RULES_335: [Heuristic; 2] = [
    Heuristic::new(&["Mojo"], Rule::Or(Matcher::Regex(&RE_139))),
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_140))),
];
static HEURISTICS_336: Heuristics = Heuristics::new(&RULES_335);
static RULES_337: [Heuristic; 2] = [
    Heuristic::new(&["JetBrains MPS"], Rule::Or(Matcher::Regex(&RE_141))),
    Heuristic::new(
        &["Mathematical Programming System"],
        Rule::Or(Matcher::Regex(&RE_142)),
    ),
];
static HEURISTICS_338: Heuristics = Heuristics::new(&RULES_337);
static NOT_340: [Matcher; 1] = [Matcher::Regex(&RE_144)];
static NESTED_339: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_340));
static NESTED_341: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_145)));
static AND_342: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_339),
    Matcher::Heuristic(&NESTED_341),
];
static RULES_343: [Heuristic; 3] = [
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_143))),
    Heuristic::new(&["Unix Assembly"], Rule::And(&AND_342)),
    Heuristic::new(&["MAXScript"], Rule::Always),
];
static HEURISTICS_344: Heuristics = Heuristics::new(&RULES_343);
static NESTED_345: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_6)));
static NOT_347: [Matcher; 1] = [Matcher::Regex(&RE_8)];
static NESTED_346: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_347));
static AND_348: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_345),
    Matcher::Heuristic(&NESTED_346),
];
static RULES_349: [Heuristic; 2] = [
    Heuristic::new(&["OMNeT++ MSG"], Rule::Or(Matcher::Regex(&RE_146))),
    Heuristic::new(&["ROS Interface"], Rule::And(&AND_348)),
];
static HEURISTICS_350: Heuristics = Heuristics::new(&RULES_349);
static RULES_351: [Heuristic; 2] = [
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_147))),
    Heuristic::new(&["Nemerle"], Rule::Or(Matcher::Regex(&RE_148))),
];
static HEURISTICS_352: Heuristics = Heuristics::new(&RULES_351);
static RULES_353: [Heuristic; 5] = [
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_149))),
    Heuristic::new(&["Gerber Image"], Rule::Or(Matcher::Regex(&RE_48))),
    Heuristic::new(&["Nickel"], Rule::Or(Matcher::Regex(&RE_150))),
    Heuristic::new(&["Text"], Rule::Or(Matcher::Regex(&RE_151))),
    Heuristic::new(&["NCL"], Rule::Or(Matcher::Regex(&RE_152))),
];
static HEURISTICS_354: Heuristics = Heuristics::new(&RULES_353);
static RULES_355: [Heuristic; 2] = [
    Heuristic::new(&["NL"], Rule::Or(Matcher::Regex(&RE_153))),
    Heuristic::new(&["NewLisp"], Rule::Always),
];
static HEURISTICS_356: Heuristics = Heuristics::new(&RULES_355);
static RULES_357: [Heuristic; 2] = [
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_154))),
    Heuristic::new(&["Noir"], Rule::Always),
];
static HEURISTICS_358: Heuristics = Heuristics::new(&RULES_357);
static RULES_359: [Heuristic; 2] = [
    Heuristic::new(&["Nushell"], Rule::Or(Matcher::Regex(&RE_155))),
    Heuristic::new(&["Nu"], Rule::Always),
];
static HEURISTICS_360: Heuristics = Heuristics::new(&RULES_359);
static RULES_361: [Heuristic; 2] = [
    Heuristic::new(
        &["Object Data Instance Notation"],
        Rule::Or(Matcher::Regex(&RE_156)),
    ),
    Heuristic::new(&["Odin"], Rule::Or(Matcher::Regex(&RE_157))),
];
static HEURISTICS_362: Heuristics = Heuristics::new(&RULES_361);
static RULES_363: [Heuristic; 2] = [
    Heuristic::new(&["Gnuplot"], Rule::Or(Matcher::Regex(&RE_158))),
    Heuristic::new(&["OpenEdge ABL"], Rule::Or(Matcher::Regex(&RE_159))),
];
static HEURISTICS_364: Heuristics = Heuristics::new(&RULES_363);
static RULES_365: [Heuristic; 2] = [
    Heuristic::new(&["Hack"], Rule::Or(Matcher::Regex(&RE_94))),
    Heuristic::new(&["PHP"], Rule::Or(Matcher::Regex(&RE_160))),
];
static HEURISTICS_366: Heuristics = Heuristics::new(&RULES_365);
static RULES_367: [Heuristic; 2] = [
    Heuristic::new(&["Pkl"], Rule::Or(Matcher::Regex(&RE_161))),
    Heuristic::new(&["Pickle"], Rule::Always),
];
static HEURISTICS_368: Heuristics = Heuristics::new(&RULES_367);
static NOT_370: [Matcher; 1] = [Matcher::Regex(&RE_163)];
static NESTED_369: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_370));
static NESTED_371: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_164)));
static AND_372: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_369),
    Matcher::Heuristic(&NESTED_371),
];
static RULES_373: [Heuristic; 3] = [
    Heuristic::new(&["Prolog"], Rule::Or(Matcher::Regex(&RE_162))),
    Heuristic::new(&["Perl"], Rule::And(&AND_372)),
    Heuristic::new(&["Raku"], Rule::Or(Matcher::Regex(&RE_165))),
];
static HEURISTICS_374: Heuristics = Heuristics::new(&RULES_373);
static RULES_375: [Heuristic; 2] = [
    Heuristic::new(&["XML Property List"], Rule::Or(Matcher::Regex(&RE_166))),
    Heuristic::new(&["OpenStep Property List"], Rule::Always),
];
static HEURISTICS_376: Heuristics = Heuristics::new(&RULES_375);
static RULES_377: [Heuristic; 1] = [Heuristic::new(
    &["Prolog"],
    Rule::Or(Matcher::Regex(&RE_167)),
)];
static HEURISTICS_378: Heuristics = Heuristics::new(&RULES_377);
static NOT_380: [Matcher; 1] = [Matcher::Regex(&RE_163)];
static NESTED_379: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_380));
static NESTED_381: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_164)));
static AND_382: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_379),
    Matcher::Heuristic(&NESTED_381),
];
static RULES_383: [Heuristic; 3] = [
    Heuristic::new(&["Perl"], Rule::And(&AND_382)),
    Heuristic::new(&["Raku"], Rule::Or(Matcher::Regex(&RE_165))),
    Heuristic::new(&["X PixMap"], Rule::Or(Matcher::Regex(&RE_168))),
];
static HEURISTICS_384: Heuristics = Heuristics::new(&RULES_383);
static RULES_385: [Heuristic; 2] = [
    Heuristic::new(&["Pod 6"], Rule::Or(Matcher::Regex(&RE_169))),
    Heuristic::new(&["Pod"], Rule::Always),
];
static HEURISTICS_386: Heuristics = Heuristics::new(&RULES_385);
static RULES_387: [Heuristic; 2] = [
    Heuristic::new(&["Pascal"], Rule::Or(Matcher::Regex(&RE_170))),
    Heuristic::new(&["Puppet"], Rule::Or(Matcher::Regex(&RE_171))),
];
static HEURISTICS_388: Heuristics = Heuristics::new(&RULES_387);
static NESTED_389: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_175)));
static NESTED_390: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_176)));
static AND_391: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_389),
    Matcher::Heuristic(&NESTED_390),
];
static RULES_392: [Heuristic; 5] = [
    Heuristic::new(&["Proguard"], Rule::Or(Matcher::Regex(&RE_172))),
    Heuristic::new(&["Prolog"], Rule::Or(Matcher::Regex(&RE_173))),
    Heuristic::new(&["INI"], Rule::Or(Matcher::Regex(&RE_174))),
    Heuristic::new(&["QMake"], Rule::And(&AND_391)),
    Heuristic::new(&["IDL"], Rule::Or(Matcher::Regex(&RE_177))),
];
static HEURISTICS_393: Heuristics = Heuristics::new(&RULES_392);
static NESTED_394: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_178)));
static NESTED_395: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_179)));
static AND_396: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_394),
    Matcher::Heuristic(&NESTED_395),
];
static NESTED_397: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_178)));
static NESTED_398: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_180)));
static AND_399: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_397),
    Matcher::Heuristic(&NESTED_398),
];
static RULES_400: [Heuristic; 4] = [
    Heuristic::new(&["INI"], Rule::And(&AND_396)),
    Heuristic::new(&["Java Properties"], Rule::And(&AND_399)),
    Heuristic::new(&["INI"], Rule::Or(Matcher::Regex(&RE_178))),
    Heuristic::new(&["Java Properties"], Rule::Or(Matcher::Regex(&RE_181))),
];
static HEURISTICS_401: Heuristics = Heuristics::new(&RULES_400);
static RULES_402: [Heuristic; 2] = [
    Heuristic::new(&["q"], Rule::Or(Matcher::Regex(&RE_182))),
    Heuristic::new(&["HiveQL"], Rule::Or(Matcher::Regex(&RE_183))),
];
static HEURISTICS_403: Heuristics = Heuristics::new(&RULES_402);
static RULES_404: [Heuristic; 2] = [
    Heuristic::new(&["Q#"], Rule::Or(Matcher::Regex(&RE_184))),
    Heuristic::new(&["Qt Script"], Rule::Or(Matcher::Regex(&RE_185))),
];
static HEURISTICS_405: Heuristics = Heuristics::new(&RULES_404);
static RULES_406: [Heuristic; 3] = [
    Heuristic::new(&["Rebol"], Rule::Or(Matcher::Regex(&RE_186))),
    Heuristic::new(&["Rez"], Rule::Or(Matcher::Regex(&RE_187))),
    Heuristic::new(&["R"], Rule::Or(Matcher::Regex(&RE_188))),
];
static HEURISTICS_407: Heuristics = Heuristics::new(&RULES_406);
static RULES_408: [Heuristic; 2] = [
    Heuristic::new(&["Reason"], Rule::Or(Matcher::Regex(&RE_189))),
    Heuristic::new(&["C++"], Rule::Or(Matcher::Regex(&RE_190))),
];
static HEURISTICS_409: Heuristics = Heuristics::new(&RULES_408);
static RULES_410: [Heuristic; 1] = [Heuristic::new(
    &["ReScript"],
    Rule::Or(Matcher::Regex(&RE_191)),
)];
static HEURISTICS_411: Heuristics = Heuristics::new(&RULES_410);
static RULES_412: [Heuristic; 1] = [Heuristic::new(
    &["RobotFramework"],
    Rule::Or(Matcher::Regex(&RE_192)),
)];
static HEURISTICS_413: Heuristics = Heuristics::new(&RULES_412);
static RULES_414: [Heuristic; 2] = [
    Heuristic::new(&["RUNOFF"], Rule::Or(Matcher::Regex(&RE_193))),
    Heuristic::new(&["Roff"], Rule::Or(Matcher::Regex(&RE_194))),
];
static HEURISTICS_415: Heuristics = Heuristics::new(&RULES_414);
static RULES_416: [Heuristic; 2] = [
    Heuristic::new(&["Python"], Rule::Or(Matcher::Regex(&RE_195))),
    Heuristic::new(&["Ren'Py"], Rule::Always),
];
static HEURISTICS_417: Heuristics = Heuristics::new(&RULES_416);
static RULES_418: [Heuristic; 3] = [
    Heuristic::new(&["Rust"], Rule::Or(Matcher::Regex(&RE_196))),
    Heuristic::new(&["RenderScript"], Rule::Or(Matcher::Regex(&RE_79))),
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_140))),
];
static HEURISTICS_419: Heuristics = Heuristics::new(&RULES_418);
static RULES_420: [Heuristic; 3] = [
    Heuristic::new(&["Unix Assembly"], Rule::Or(Matcher::Regex(&RE_197))),
    Heuristic::new(&["Assembly"], Rule::Or(Matcher::Regex(&RE_198))),
    Heuristic::new(&["Motorola 68K Assembly"], Rule::Or(Matcher::Regex(&RE_17))),
];
static HEURISTICS_421: Heuristics = Heuristics::new(&RULES_420);
static RULES_422: [Heuristic; 2] = [
    Heuristic::new(&["SuperCollider"], Rule::Or(Matcher::Regex(&RE_199))),
    Heuristic::new(&["Scala"], Rule::Or(Matcher::Regex(&RE_200))),
];
static HEURISTICS_423: Heuristics = Heuristics::new(&RULES_422);
static RULES_424: [Heuristic; 2] = [
    Heuristic::new(&["SuperCollider"], Rule::Or(Matcher::Regex(&RE_201))),
    Heuristic::new(&["Markdown"], Rule::Or(Matcher::Regex(&RE_202))),
];
static HEURISTICS_425: Heuristics = Heuristics::new(&RULES_424);
static RULES_426: [Heuristic; 2] = [
    Heuristic::new(&["Tree-sitter Query"], Rule::Or(Matcher::Regex(&RE_203))),
    Heuristic::new(&["Scheme"], Rule::Or(Matcher::Regex(&RE_204))),
];
static HEURISTICS_427: Heuristics = Heuristics::new(&RULES_426);
static RULES_428: [Heuristic; 2] = [
    Heuristic::new(&["Solidity"], Rule::Or(Matcher::Regex(&RE_205))),
    Heuristic::new(&["Gerber Image"], Rule::Or(Matcher::Regex(&RE_48))),
];
static HEURISTICS_429: Heuristics = Heuristics::new(&RULES_428);
static RULES_430: [Heuristic; 5] = [
    Heuristic::new(&["PLpgSQL"], Rule::Or(Matcher::Regex(&RE_206))),
    Heuristic::new(&["SQLPL"], Rule::Or(Matcher::Regex(&RE_207))),
    Heuristic::new(&["PLSQL"], Rule::Or(Matcher::Regex(&RE_208))),
    Heuristic::new(&["TSQL"], Rule::Or(Matcher::Regex(&RE_209))),
    Heuristic::new(&["SQL"], Rule::Always),
];
static HEURISTICS_431: Heuristics = Heuristics::new(&RULES_430);
static RULES_432: [Heuristic; 1] = [Heuristic::new(
    &["SubRip Text"],
    Rule::Or(Matcher::Regex(&RE_210)),
)];
static HEURISTICS_433: Heuristics = Heuristics::new(&RULES_432);
static NESTED_434: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_6)));
static NESTED_435: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_7)));
static NOT_437: [Matcher; 1] = [Matcher::Regex(&RE_8)];
static NESTED_436: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_437));
static AND_438: [Matcher; 3] = [
    Matcher::Heuristic(&NESTED_434),
    Matcher::Heuristic(&NESTED_435),
    Matcher::Heuristic(&NESTED_436),
];
static RULES_439: [Heuristic; 1] = [Heuristic::new(&["ROS Interface"], Rule::And(&AND_438))];
static HEURISTICS_440: Heuristics = Heuristics::new(&RULES_439);
static RULES_441: [Heuristic; 2] = [
    Heuristic::new(&["StringTemplate"], Rule::Or(Matcher::Regex(&RE_211))),
    Heuristic::new(&["Smalltalk"], Rule::Or(Matcher::Regex(&RE_212))),
];
static HEURISTICS_442: Heuristics = Heuristics::new(&RULES_441);
static RULES_443: [Heuristic; 2] = [
    Heuristic::new(&["STAR"], Rule::Or(Matcher::Regex(&RE_213))),
    Heuristic::new(&["Starlark"], Rule::Always),
];
static HEURISTICS_444: Heuristics = Heuristics::new(&RULES_443);
static RULES_445: [Heuristic; 1] = [Heuristic::new(&["STL"], Rule::Or(Matcher::Regex(&RE_214)))];
static HEURISTICS_446: Heuristics = Heuristics::new(&RULES_445);
static RULES_447: [Heuristic; 2] = [
    Heuristic::new(&["Survex data"], Rule::Or(Matcher::Regex(&RE_215))),
    Heuristic::new(&["mdsvex"], Rule::Always),
];
static HEURISTICS_448: Heuristics = Heuristics::new(&RULES_447);
static RULES_449: [Heuristic; 2] = [
    Heuristic::new(&["Sway"], Rule::Or(Matcher::Regex(&RE_216))),
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_149))),
];
static HEURISTICS_450: Heuristics = Heuristics::new(&RULES_449);
static NOT_452: [Matcher; 1] = [Matcher::Regex(&RE_163)];
static NESTED_451: Heuristic = Heuristic::new(&[""], Rule::Not(&NOT_452));
static NESTED_453: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_164)));
static AND_454: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_451),
    Matcher::Heuristic(&NESTED_453),
];
static RULES_455: [Heuristic; 3] = [
    Heuristic::new(&["Perl"], Rule::And(&AND_454)),
    Heuristic::new(&["Raku"], Rule::Or(Matcher::Regex(&RE_217))),
    Heuristic::new(&["Turing"], Rule::Or(Matcher::Regex(&RE_218))),
];
static HEURISTICS_456: Heuristics = Heuristics::new(&RULES_455);
static RULES_457: [Heuristic; 2] = [
    Heuristic::new(&["JSON"], Rule::Or(Matcher::Regex(&RE_219))),
    Heuristic::new(&["Tact"], Rule::Always),
];
static HEURISTICS_458: Heuristics = Heuristics::new(&RULES_457);
static RULES_459: [Heuristic; 1] = [Heuristic::new(
    &["Java Server Pages"],
    Rule::Or(Matcher::Regex(&RE_220)),
)];
static HEURISTICS_460: Heuristics = Heuristics::new(&RULES_459);
static NESTED_461: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_221)));
static NESTED_462: Heuristic = Heuristic::new(&[""], Rule::Or(Matcher::Regex(&RE_222)));
static AND_463: [Matcher; 2] = [
    Matcher::Heuristic(&NESTED_461),
    Matcher::Heuristic(&NESTED_462),
];
static RULES_464: [Heuristic; 2] = [
    Heuristic::new(&["Teal"], Rule::And(&AND_463)),
    Heuristic::new(&["Type Language"], Rule::Always),
];
static HEURISTICS_465: Heuristics = Heuristics::new(&RULES_464);
static RULES_466: [Heuristic; 1] = [Heuristic::new(
    &["TL-Verilog"],
    Rule::Or(Matcher::Regex(&RE_223)),
)];
static HEURISTICS_467: Heuristics = Heuristics::new(&RULES_466);
static RULES_468: [Heuristic; 2] = [
    Heuristic::new(
        &["World of Warcraft Addon Data"],
        Rule::Or(Matcher::Regex(&RE_224)),
    ),
    Heuristic::new(&["TeX"], Rule::Or(Matcher::Regex(&RE_225))),
];
static HEURISTICS_469: Heuristics = Heuristics::new(&RULES_468);
static RULES_470: [Heuristic; 2] = [
    Heuristic::new(&["Go Template"], Rule::Or(Matcher::Regex(&RE_226))),
    Heuristic::new(&["Smarty"], Rule::Or(Matcher::RubyOnly)),
];
static HEURISTICS_471: Heuristics = Heuristics::new(&RULES_470);
static RULES_472: [Heuristic; 2] = [
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_227))),
    Heuristic::new(&["TypeScript"], Rule::Always),
];
static HEURISTICS_473: Heuristics = Heuristics::new(&RULES_472);
static RULES_474: [Heuristic; 2] = [
    Heuristic::new(&["TypeSpec"], Rule::Or(Matcher::Regex(&RE_228))),
    Heuristic::new(&["TSPLIB data"], Rule::Or(Matcher::Regex(&RE_229))),
];
static HEURISTICS_475: Heuristics = Heuristics::new(&RULES_474);
static RULES_476: [Heuristic; 2] = [
    Heuristic::new(&["GAP"], Rule::Or(Matcher::Regex(&RE_230))),
    Heuristic::new(&["Scilab"], Rule::Always),
];
static HEURISTICS_477: Heuristics = Heuristics::new(&RULES_476);
static RULES_478: [Heuristic; 2] = [
    Heuristic::new(&["XML"], Rule::Or(Matcher::Regex(&RE_231))),
    Heuristic::new(&["TSX"], Rule::Always),
];
static HEURISTICS_479: Heuristics = Heuristics::new(&RULES_478);
static RULES_480: [Heuristic; 4] = [
    Heuristic::new(&["Vim Help File"], Rule::Or(Matcher::RubyOnly)),
    Heuristic::new(&["Hosts File"], Rule::Or(Matcher::RubyOnly)),
    Heuristic::new(&["Adblock Filter List"], Rule::Or(Matcher::RubyOnly)),
    Heuristic::new(&["Text"], Rule::Always),
];
static HEURISTICS_481: Heuristics = Heuristics::new(&RULES_480);
static RULES_482: [Heuristic; 2] = [
    Heuristic::new(&["Typst"], Rule::Or(Matcher::Regex(&RE_232))),
    Heuristic::new(&["XML"], Rule::Always),
];
static HEURISTICS_483: Heuristics = Heuristics::new(&RULES_482);
static RULES_484: [Heuristic; 1] = [Heuristic::new(&["INI"], Rule::Or(Matcher::Regex(&RE_233)))];
static HEURISTICS_485: Heuristics = Heuristics::new(&RULES_484);
static RULES_486: [Heuristic; 3] = [
    Heuristic::new(&["Rocq Prover"], Rule::Or(Matcher::Regex(&RE_234))),
    Heuristic::new(&["Verilog"], Rule::Or(Matcher::Regex(&RE_235))),
    Heuristic::new(&["V"], Rule::Or(Matcher::Regex(&RE_236))),
];
static HEURISTICS_487: Heuristics = Heuristics::new(&RULES_486);
static RULES_488: [Heuristic; 2] = [
    Heuristic::new(&["Vim Script"], Rule::Or(Matcher::Regex(&RE_237))),
    Heuristic::new(&["VBA"], Rule::Always),
];
static HEURISTICS_489: Heuristics = Heuristics::new(&RULES_488);
static RULES_490: [Heuristic; 2] = [
    Heuristic::new(&["TSV"], Rule::Or(Matcher::Regex(&RE_238))),
    Heuristic::new(&["vCard"], Rule::Or(Matcher::Regex(&RE_239))),
];
static HEURISTICS_491: Heuristics = Heuristics::new(&RULES_490);
static RULES_492: [Heuristic; 2] = [
    Heuristic::new(&["OpenEdge ABL"], Rule::Or(Matcher::Regex(&RE_240))),
    Heuristic::new(&["CWeb"], Rule::Or(Matcher::Regex(&RE_241))),
];
static HEURISTICS_493: Heuristics = Heuristics::new(&RULES_492);
static RULES_494: [Heuristic; 4] = [
    Heuristic::new(&["DirectX 3D File"], Rule::Or(Matcher::Regex(&RE_242))),
    Heuristic::new(&["RPC"], Rule::Or(Matcher::Regex(&RE_243))),
    Heuristic::new(&["Logos"], Rule::Or(Matcher::Regex(&RE_244))),
    Heuristic::new(&["Linker Script"], Rule::Or(Matcher::Regex(&RE_245))),
];
static HEURISTICS_495: Heuristics = Heuristics::new(&RULES_494);
static RULES_496: [Heuristic; 4] = [
    Heuristic::new(&["MiniYAML"], Rule::Or(Matcher::Regex(&RE_246))),
    Heuristic::new(&["OASv2-yaml"], Rule::Or(Matcher::Regex(&RE_247))),
    Heuristic::new(&["OASv3-yaml"], Rule::Or(Matcher::Regex(&RE_248))),
    Heuristic::new(&["YAML"], Rule::Always),
];
static HEURISTICS_497: Heuristics = Heuristics::new(&RULES_496);
static RULES_498: [Heuristic; 4] = [
    Heuristic::new(&["MiniYAML"], Rule::Or(Matcher::Regex(&RE_246))),
    Heuristic::new(&["OASv2-yaml"], Rule::Or(Matcher::Regex(&RE_247))),
    Heuristic::new(&["OASv3-yaml"], Rule::Or(Matcher::Regex(&RE_248))),
    Heuristic::new(&["YAML"], Rule::Always),
];
static HEURISTICS_499: Heuristics = Heuristics::new(&RULES_498);
static RULES_500: [Heuristic; 2] = [
    Heuristic::new(&["JSON"], Rule::Or(Matcher::Regex(&RE_98))),
    Heuristic::new(&["Yacc"], Rule::Always),
];
static HEURISTICS_501: Heuristics = Heuristics::new(&RULES_500);

/// ContentHeuristics, sorted by extension for binary search.
pub(crate) static CONTENT_HEURISTICS: &[(&str, &Heuristics)] = &[
    (".1", &HEURISTICS_9),
    (".1in", &HEURISTICS_18),
    (".1m", &HEURISTICS_27),
    (".1x", &HEURISTICS_36),
    (".2", &HEURISTICS_45),
    (".3", &HEURISTICS_54),
    (".3in", &HEURISTICS_63),
    (".3m", &HEURISTICS_72),
    (".3p", &HEURISTICS_81),
    (".3pm", &HEURISTICS_90),
    (".3qt", &HEURISTICS_99),
    (".3x", &HEURISTICS_108),
    (".4", &HEURISTICS_117),
    (".5", &HEURISTICS_126),
    (".6", &HEURISTICS_135),
    (".7", &HEURISTICS_144),
    (".8", &HEURISTICS_153),
    (".9", &HEURISTICS_162),
    (".action", &HEURISTICS_169),
    (".al", &HEURISTICS_173),
    (".alg", &HEURISTICS_175),
    (".app", &HEURISTICS_177),
    (".as", &HEURISTICS_179),
    (".asc", &HEURISTICS_181),
    (".asm", &HEURISTICS_183),
    (".asy", &HEURISTICS_185),
    (".bas", &HEURISTICS_191),
    (".bb", &HEURISTICS_193),
    (".bf", &HEURISTICS_195),
    (".bi", &HEURISTICS_201),
    (".bs", &HEURISTICS_203),
    (".bst", &HEURISTICS_205),
    (".builds", &HEURISTICS_207),
    (".cairo", &HEURISTICS_209),
    (".ch", &HEURISTICS_211),
    (".cl", &HEURISTICS_213),
    (".cls", &HEURISTICS_218),
    (".cmp", &HEURISTICS_220),
    (".cs", &HEURISTICS_222),
    (".csc", &HEURISTICS_224),
    (".csl", &HEURISTICS_226),
    (".d", &HEURISTICS_228),
    (".dsp", &HEURISTICS_230),
    (".e", &HEURISTICS_232),
    (".ecl", &HEURISTICS_234),
    (".es", &HEURISTICS_236),
    (".ex", &HEURISTICS_238),
    (".f", &HEURISTICS_240),
    (".for", &HEURISTICS_242),
    (".fr", &HEURISTICS_244),
    (".frm", &HEURISTICS_252),
    (".fs", &HEURISTICS_254),
    (".ftl", &HEURISTICS_256),
    (".g", &HEURISTICS_258),
    (".gd", &HEURISTICS_260),
    (".gml", &HEURISTICS_262),
    (".gs", &HEURISTICS_264),
    (".gsc", &HEURISTICS_266),
    (".gsh", &HEURISTICS_268),
    (".gts", &HEURISTICS_271),
    (".h", &HEURISTICS_273),
    (".hh", &HEURISTICS_275),
    (".html", &HEURISTICS_277),
    (".i", &HEURISTICS_279),
    (".ice", &HEURISTICS_281),
    (".inc", &HEURISTICS_283),
    (".json", &HEURISTICS_285),
    (".k", &HEURISTICS_287),
    (".l", &HEURISTICS_289),
    (".lean", &HEURISTICS_291),
    (".lisp", &HEURISTICS_293),
    (".lp", &HEURISTICS_295),
    (".ls", &HEURISTICS_297),
    (".lsp", &HEURISTICS_299),
    (".m", &HEURISTICS_304),
    (".m4", &HEURISTICS_306),
    (".man", &HEURISTICS_315),
    (".mask", &HEURISTICS_317),
    (".mc", &HEURISTICS_319),
    (".md", &HEURISTICS_321),
    (".mdoc", &HEURISTICS_330),
    (".ml", &HEURISTICS_332),
    (".mod", &HEURISTICS_334),
    (".mojo", &HEURISTICS_336),
    (".mps", &HEURISTICS_338),
    (".ms", &HEURISTICS_344),
    (".msg", &HEURISTICS_350),
    (".n", &HEURISTICS_352),
    (".ncl", &HEURISTICS_354),
    (".nl", &HEURISTICS_356),
    (".nr", &HEURISTICS_358),
    (".nu", &HEURISTICS_360),
    (".odin", &HEURISTICS_362),
    (".p", &HEURISTICS_364),
    (".php", &HEURISTICS_366),
    (".pkl", &HEURISTICS_368),
    (".pl", &HEURISTICS_374),
    (".plist", &HEURISTICS_376),
    (".plt", &HEURISTICS_378),
    (".pm", &HEURISTICS_384),
    (".pod", &HEURISTICS_386),
    (".pp", &HEURISTICS_388),
    (".pro", &HEURISTICS_393),
    (".properties", &HEURISTICS_401),
    (".q", &HEURISTICS_403),
    (".qs", &HEURISTICS_405),
    (".r", &HEURISTICS_407),
    (".re", &HEURISTICS_409),
    (".res", &HEURISTICS_411),
    (".resource", &HEURISTICS_413),
    (".rno", &HEURISTICS_415),
    (".rpy", &HEURISTICS_417),
    (".rs", &HEURISTICS_419),
    (".s", &HEURISTICS_421),
    (".sc", &HEURISTICS_423),
    (".scd", &HEURISTICS_425),
    (".scm", &HEURISTICS_427),
    (".sol", &HEURISTICS_429),
    (".sql", &HEURISTICS_431),
    (".srt", &HEURISTICS_433),
    (".srv", &HEURISTICS_440),
    (".st", &HEURISTICS_442),
    (".star", &HEURISTICS_444),
    (".stl", &HEURISTICS_446),
    (".svx", &HEURISTICS_448),
    (".sw", &HEURISTICS_450),
    (".t", &HEURISTICS_456),
    (".tact", &HEURISTICS_458),
    (".tag", &HEURISTICS_460),
    (".tl", &HEURISTICS_465),
    (".tlv", &HEURISTICS_467),
    (".toc", &HEURISTICS_469),
    (".tpl", &HEURISTICS_471),
    (".ts", &HEURISTICS_473),
    (".tsp", &HEURISTICS_475),
    (".tst", &HEURISTICS_477),
    (".tsx", &HEURISTICS_479),
    (".txt", &HEURISTICS_481),
    (".typ", &HEURISTICS_483),
    (".url", &HEURISTICS_485),
    (".v", &HEURISTICS_487),
    (".vba", &HEURISTICS_489),
    (".vcf", &HEURISTICS_491),
    (".w", &HEURISTICS_493),
    (".x", &HEURISTICS_495),
    (".yaml", &HEURISTICS_497),
    (".yml", &HEURISTICS_499),
    (".yy", &HEURISTICS_501),
];
