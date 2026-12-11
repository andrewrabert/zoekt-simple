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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_ctags_kind_aliases() {
        let cases = [
            ("accessor", SymbolKind::Accessor),
            ("setter", SymbolKind::Accessor),
            ("getter", SymbolKind::Accessor),
            ("chapter", SymbolKind::Chapter),
            ("class", SymbolKind::Class),
            ("classes", SymbolKind::Class),
            ("constant", SymbolKind::Constant),
            ("const", SymbolKind::Constant),
            ("define", SymbolKind::Define),
            ("enum", SymbolKind::Enum),
            ("enumerator", SymbolKind::EnumConstant),
            ("enumConstant", SymbolKind::EnumConstant),
            ("enumMember", SymbolKind::EnumConstant),
            ("field", SymbolKind::Field),
            ("member", SymbolKind::Field),
            ("function", SymbolKind::Function),
            ("func", SymbolKind::Function),
            ("interface", SymbolKind::Interface),
            ("local", SymbolKind::Local),
            ("method", SymbolKind::Method),
            ("alias", SymbolKind::MethodAlias),
            ("module", SymbolKind::Module),
            ("namespace", SymbolKind::Namespace),
            ("object", SymbolKind::Object),
            ("package", SymbolKind::Package),
            ("section", SymbolKind::Section),
            ("singletonMethod", SymbolKind::SingletonMethod),
            ("struct", SymbolKind::Struct),
            ("subsection", SymbolKind::Subsection),
            ("trait", SymbolKind::Trait),
            ("type", SymbolKind::Type),
            ("typeAlias", SymbolKind::TypeAlias),
            ("talias", SymbolKind::TypeAlias),
            ("typdef", SymbolKind::TypeAlias),
            ("union", SymbolKind::Union),
            ("var", SymbolKind::Variable),
            ("variable", SymbolKind::Variable),
        ];
        for (kind, expected) in cases {
            assert_eq!(SymbolKind::from(kind), expected, "{kind}");
        }
    }

    #[test]
    fn compares_kinds_case_insensitively() {
        assert_eq!(SymbolKind::from("FUNCTION"), SymbolKind::Function);
        assert_eq!(SymbolKind::from("Class"), SymbolKind::Class);
    }

    #[test]
    fn mixed_case_go_arms_never_match_like_go() {
        assert_eq!(SymbolKind::from("methodAlias"), SymbolKind::Other);
        assert_eq!(SymbolKind::from("methodSpec"), SymbolKind::Other);
    }

    #[test]
    fn unknown_kinds_are_other() {
        assert_eq!(SymbolKind::from(""), SymbolKind::Other);
        assert_eq!(SymbolKind::from("typedef"), SymbolKind::Other);
        assert_eq!(SymbolKind::from("macro"), SymbolKind::Other);
    }
}
