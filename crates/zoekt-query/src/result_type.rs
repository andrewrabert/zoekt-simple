//! Result type selection (Go `query.Type`).

use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

use crate::parse::ParseError;
use crate::q::Q;

/// The kind of result a query returns; ordered as Go's `TypeFileMatch` < `TypeFileName` < `TypeRepo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResultType {
    FileMatch,
    FileName,
    Repo,
}

/// Changes the result type of its child query.
#[derive(Clone, Debug)]
pub struct Type {
    pub kind: ResultType,
    pub child: TypeChild,
}

/// The child of a `type:` query; unbound while the parser has not attached its list yet.
#[derive(Clone, Debug)]
pub enum TypeChild {
    Unbound,
    Bound(Box<Q>),
}

impl FromStr for ResultType {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<ResultType, ParseError> {
        match s {
            "filematch" => Ok(ResultType::FileMatch),
            "filename" | "file" => Ok(ResultType::FileName),
            "repo" => Ok(ResultType::Repo),
            _ => Err(ParseError::UnknownType { arg: s.to_owned() }),
        }
    }
}

impl Display for Type {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            ResultType::FileMatch => "filematch",
            ResultType::FileName => "filename",
            ResultType::Repo => "repo",
        };
        match &self.child {
            TypeChild::Bound(child) => write!(f, "(type:{kind} {child})"),
            // Go's %s of a nil Q.
            TypeChild::Unbound => write!(f, "(type:{kind} %!s(<nil>))"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_result_type_name() {
        assert_eq!(
            "filematch".parse::<ResultType>().unwrap(),
            ResultType::FileMatch
        );
        assert_eq!(
            "filename".parse::<ResultType>().unwrap(),
            ResultType::FileName
        );
        assert_eq!("file".parse::<ResultType>().unwrap(), ResultType::FileName);
        assert_eq!("repo".parse::<ResultType>().unwrap(), ResultType::Repo);
    }

    #[test]
    fn rejects_unknown_result_type() {
        let err = "Repo".parse::<ResultType>().unwrap_err();
        assert!(matches!(err, ParseError::UnknownType { ref arg } if arg == "Repo"));
    }

    #[test]
    fn orders_file_match_before_file_name_before_repo() {
        assert!(ResultType::FileMatch < ResultType::FileName);
        assert!(ResultType::FileName < ResultType::Repo);
        assert_eq!(
            ResultType::Repo.min(ResultType::FileMatch),
            ResultType::FileMatch
        );
    }

    #[test]
    fn displays_bound_type_with_child() {
        let typ = Type {
            kind: ResultType::FileName,
            child: TypeChild::Bound(Box::new("foo".parse::<Q>().unwrap())),
        };
        assert_eq!(typ.to_string(), r#"(type:filename substr:"foo")"#);
    }

    #[test]
    fn displays_unbound_type_as_go_nil() {
        let typ = Type {
            kind: ResultType::Repo,
            child: TypeChild::Unbound,
        };
        assert_eq!(typ.to_string(), "(type:repo %!s(<nil>))");
    }
}
