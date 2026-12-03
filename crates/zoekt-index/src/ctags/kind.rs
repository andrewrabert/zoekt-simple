//! Normalized symbol kinds (Go internal/ctags ParseSymbolKind).

/// The kind of a symbol, normalized across ctags implementations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SymbolKind {
    Accessor,
    Chapter,
    Class,
    Constant,
    Define,
    Enum,
    EnumConstant,
    Field,
    Function,
    Interface,
    Local,
    Method,
    MethodAlias,
    MethodSpec,
    Module,
    Namespace,
    Object,
    Other,
    Package,
    Section,
    SingletonMethod,
    Struct,
    Subsection,
    Trait,
    Type,
    TypeAlias,
    Union,
    Variable,
}

impl From<&str> for SymbolKind {
    /// Go compares the lower-cased kind, so the mixed-case "methodAlias" and
    /// "methodSpec" arms can never match; they are kept as Go has them.
    fn from(kind: &str) -> SymbolKind {
        let kind = kind.to_lowercase();
        match kind.as_str() {
            "accessor" | "setter" | "getter" => SymbolKind::Accessor,
            "chapter" => SymbolKind::Chapter,
            "class" | "classes" => SymbolKind::Class,
            "constant" | "const" => SymbolKind::Constant,
            "define" => SymbolKind::Define,
            "enum" => SymbolKind::Enum,
            "enumerator" | "enumconstant" | "enummember" => SymbolKind::EnumConstant,
            "field" | "member" => SymbolKind::Field,
            "function" | "func" => SymbolKind::Function,
            "interface" => SymbolKind::Interface,
            "local" => SymbolKind::Local,
            "method" => SymbolKind::Method,
            "methodAlias" | "alias" => SymbolKind::MethodAlias,
            "methodSpec" => SymbolKind::MethodSpec,
            "module" => SymbolKind::Module,
            "namespace" => SymbolKind::Namespace,
            "object" => SymbolKind::Object,
            "package" => SymbolKind::Package,
            "section" => SymbolKind::Section,
            "singletonmethod" => SymbolKind::SingletonMethod,
            "struct" => SymbolKind::Struct,
            "subsection" => SymbolKind::Subsection,
            "trait" => SymbolKind::Trait,
            "type" => SymbolKind::Type,
            "typealias" | "talias" | "typdef" => SymbolKind::TypeAlias,
            "union" => SymbolKind::Union,
            "var" | "variable" => SymbolKind::Variable,
            _ => SymbolKind::Other,
        }
    }
}
