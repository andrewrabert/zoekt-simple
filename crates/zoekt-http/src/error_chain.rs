use std::error::Error;
use std::fmt;

/// Renders an error followed by each of its causes, separated by `": "`.
#[derive(Debug, Clone, Copy)]
pub struct ErrorChain<'a>(pub &'a (dyn Error + 'static));

impl fmt::Display for ErrorChain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut cause = self.0.source();
        while let Some(err) = cause {
            write!(f, ": {err}")?;
            cause = err.source();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Layer {
        message: &'static str,
        cause: Option<Box<Layer>>,
    }

    impl fmt::Display for Layer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.message)
        }
    }

    impl Error for Layer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.cause
                .as_deref()
                .map(|cause| cause as &(dyn Error + 'static))
        }
    }

    #[test]
    fn error_without_cause_renders_alone() {
        let err = Layer {
            message: "outer",
            cause: None,
        };
        assert_eq!(ErrorChain(&err).to_string(), "outer");
    }

    #[test]
    fn every_cause_follows_separated_by_colons() {
        let err = Layer {
            message: "outer",
            cause: Some(Box::new(Layer {
                message: "middle",
                cause: Some(Box::new(Layer {
                    message: "inner",
                    cause: None,
                })),
            })),
        };
        assert_eq!(ErrorChain(&err).to_string(), "outer: middle: inner");
    }
}
