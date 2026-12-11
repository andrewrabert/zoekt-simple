//! Reads a shard's table of contents and splits the file into comparable parts.
//! Parts don't depend on absolute file positions, so a metadata section that
//! differs in length doesn't shift every later section into a mismatch.

use std::path::{Path, PathBuf};

use crate::normalize;

#[derive(Debug, thiserror::Error)]
pub enum ShardError {
    #[error("read {}", .0.display())]
    Read(PathBuf, #[source] std::io::Error),
    #[error("{}: truncated at byte {}", .0.display(), .1)]
    Truncated(PathBuf, usize),
    #[error("{}: untagged table of contents is not supported", .0.display())]
    Untagged(PathBuf),
    #[error("{}: unknown section kind {}", .0.display(), .1)]
    UnknownKind(PathBuf, u64),
}

/// A named slice of a shard, normalized where it holds per-run values.
#[derive(Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    off: u32,
    sz: u32,
}

enum Section {
    Simple(Span),
    Compound { data: Span, index: Span },
}

struct Cursor<'a> {
    path: &'a Path,
    bytes: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], ShardError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len());
        let end = end.ok_or_else(|| ShardError::Truncated(self.path.to_owned(), self.pos))?;
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32, ShardError> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn varint(&mut self) -> Result<u64, ShardError> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(ShardError::Truncated(self.path.to_owned(), self.pos))
    }

    fn span(&mut self) -> Result<Span, ShardError> {
        Ok(Span {
            off: self.u32()?,
            sz: self.u32()?,
        })
    }
}

pub fn parts(path: &Path, side_root: &Path) -> Result<Vec<Part>, ShardError> {
    let bytes = std::fs::read(path).map_err(|e| ShardError::Read(path.to_owned(), e))?;
    let truncated = || ShardError::Truncated(path.to_owned(), bytes.len());
    let tail = bytes.len().checked_sub(8).ok_or_else(truncated)?;
    let mut cursor = Cursor {
        path,
        bytes: &bytes,
        pos: tail,
    };
    let toc = cursor.span()?;
    cursor.pos = toc.off as usize;
    if cursor.u32()? != 0 {
        return Err(ShardError::Untagged(path.to_owned()));
    }
    let toc_end = (toc.off as usize).saturating_add(toc.sz as usize);
    let mut sections = Vec::new();
    while cursor.pos < toc_end {
        let len = cursor.varint()? as usize;
        let tag = String::from_utf8_lossy(cursor.take(len)?).into_owned();
        let section = match cursor.varint()? {
            0 => Section::Simple(cursor.span()?),
            1 | 2 => Section::Compound {
                data: cursor.span()?,
                index: cursor.span()?,
            },
            other => return Err(ShardError::UnknownKind(path.to_owned(), other)),
        };
        sections.push((tag, section));
    }

    let slice = |span: Span| -> Result<&[u8], ShardError> {
        let start = span.off as usize;
        let end = start
            .checked_add(span.sz as usize)
            .filter(|&end| end <= bytes.len());
        end.map(|end| &bytes[start..end]).ok_or_else(truncated)
    };

    let mut layout: Vec<(u32, String)> = Vec::new();
    let mut out = Vec::new();
    for (tag, section) in &sections {
        match section {
            Section::Simple(span) => {
                layout.push((span.off, format!("{tag} simple")));
                let content = slice(*span)?;
                let content = match tag.as_str() {
                    "metaData" | "repoMetaData" => normalize::shard_json(content, side_root),
                    _ => content.to_vec(),
                };
                out.push(Part {
                    name: tag.clone(),
                    bytes: content,
                });
            }
            Section::Compound { data, index } => {
                layout.push((data.off, format!("{tag} data")));
                layout.push((index.off, format!("{tag} index")));
                out.push(Part {
                    name: format!("{tag}.data"),
                    bytes: slice(*data)?.to_vec(),
                });
                let relative: Vec<u8> = slice(*index)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|o| u32::from_be_bytes(*o).wrapping_sub(data.off))
                    .flat_map(u32::to_be_bytes)
                    .collect();
                out.push(Part {
                    name: format!("{tag}.index"),
                    bytes: relative,
                });
            }
        }
    }
    layout.sort();
    let order: Vec<String> = layout.into_iter().map(|(_, name)| name).collect();
    out.insert(
        0,
        Part {
            name: "section order".to_owned(),
            bytes: order.join("\n").into_bytes(),
        },
    );
    Ok(out)
}
