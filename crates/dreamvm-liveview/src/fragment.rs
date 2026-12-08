//! A bounded vocabulary for runtime HTML content.

use crate::html::escape_bounded;
use crate::render::DynamicValue;
use crate::{Dynamic, Field, Href, MapValueRef, ProjectionBudget, RenderField, Value, ViewError};

const MAX_BYTES: usize = 65_536;
const MAX_DEPTH: usize = 4;
const MAX_ITEMS: usize = 1024;

/// Bounded runtime HTML made from escaped text, emphasis, links and lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeFragment {
    node: Node,
    bytes: usize,
    depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Field)]
enum Node {
    Text {
        text: String,
    },
    Emphasis {
        text: String,
    },
    Link {
        href: Href,
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<SafeFragment>,
    },
}

impl SafeFragment {
    /// Create an escaped text fragment.
    ///
    /// # Errors
    /// Returns an error when the text exceeds the fragment size limit.
    pub fn text(text: impl AsRef<str>) -> Result<Self, ViewError> {
        Self::from_node(Node::Text {
            text: copy_text(text.as_ref())?,
        })
    }

    /// Create emphasized escaped text.
    ///
    /// # Errors
    /// Returns an error when the text exceeds the fragment size limit.
    pub fn emphasis(text: impl AsRef<str>) -> Result<Self, ViewError> {
        let text = text.as_ref();
        check_size(9_usize.saturating_add(text.len()))?;
        Self::from_node(Node::Emphasis {
            text: copy_text(text)?,
        })
    }

    /// Create a link with a validated destination and escaped label.
    ///
    /// # Errors
    /// Returns an error when the label and destination exceed the fragment size limit.
    pub fn link(href: impl Into<Href>, text: impl AsRef<str>) -> Result<Self, ViewError> {
        let href = href.into();
        let text = text.as_ref();
        check_size((15 + href.as_str().len()).saturating_add(text.len()))?;
        Self::from_node(Node::Link {
            href,
            text: copy_text(text)?,
        })
    }

    /// Create an unordered list.
    ///
    /// # Errors
    /// Returns an error when the list exceeds the fragment bounds.
    pub fn unordered_list(items: Vec<Self>) -> Result<Self, ViewError> {
        Self::from_node(Node::List {
            ordered: false,
            items,
        })
    }

    /// Create an ordered list.
    ///
    /// # Errors
    /// Returns an error when the list exceeds the fragment bounds.
    pub fn ordered_list(items: Vec<Self>) -> Result<Self, ViewError> {
        Self::from_node(Node::List {
            ordered: true,
            items,
        })
    }

    fn from_node(node: Node) -> Result<Self, ViewError> {
        let (bytes, depth) = match &node {
            Node::Text { text } => (text.len(), 1),
            Node::Emphasis { text } => (9 + text.len(), 1),
            Node::Link { href, text } => (15 + href.as_str().len() + text.len(), 1),
            Node::List { items, .. } => {
                if items.len() > MAX_ITEMS {
                    return Err(ViewError::limit("fragment_items", MAX_ITEMS));
                }
                let mut bytes = 9;
                let mut depth = 1;
                for item in items {
                    bytes += 9 + item.bytes;
                    depth = depth.max(1 + item.depth);
                }
                (bytes, depth)
            }
        };
        check_size(bytes)?;
        if depth > MAX_DEPTH {
            return Err(ViewError::limit("fragment_depth", MAX_DEPTH));
        }
        Ok(Self { node, bytes, depth })
    }

    fn render_into(&self, out: &mut String, b: &ProjectionBudget) -> Result<(), ViewError> {
        b.nested(|| match &self.node {
            Node::Text { text } => append_escaped(out, text, b),
            Node::Emphasis { text } => {
                append_tag(out, "<em>", b)?;
                append_escaped(out, text, b)?;
                append_tag(out, "</em>", b)
            }
            Node::Link { href, text } => {
                append_tag(out, "<a href=\"", b)?;
                append_escaped(out, href.as_str(), b)?;
                append_tag(out, "\">", b)?;
                append_escaped(out, text, b)?;
                append_tag(out, "</a>", b)
            }
            Node::List { ordered, items } => {
                if items.len() > b.row_limit() {
                    return Err(ViewError::limit("rows", b.row_limit()));
                }
                let (open, close) = if *ordered {
                    ("<ol>", "</ol>")
                } else {
                    ("<ul>", "</ul>")
                };
                append_tag(out, open, b)?;
                for child in items {
                    append_tag(out, "<li>", b)?;
                    child.render_into(out, b)?;
                    append_tag(out, "</li>", b)?;
                }
                append_tag(out, close, b)
            }
        })
    }
}

fn check_size(bytes: usize) -> Result<(), ViewError> {
    if bytes > MAX_BYTES {
        return Err(ViewError::limit("fragment_bytes", MAX_BYTES));
    }
    Ok(())
}

fn copy_text(text: &str) -> Result<String, ViewError> {
    check_size(text.len())?;
    let mut out = String::new();
    out.try_reserve(text.len())
        .map_err(|_| ViewError::allocation_refused())?;
    out.push_str(text);
    Ok(out)
}

fn append(out: &mut String, text: &str, b: &ProjectionBudget) -> Result<(), ViewError> {
    let cap = MAX_BYTES.min(b.limits.binary_bytes);
    if text.len() > cap.saturating_sub(out.len()) {
        return Err(ViewError::limit("binary_bytes", cap));
    }
    out.try_reserve(text.len())
        .map_err(|_| ViewError::allocation_refused())?;
    out.push_str(text);
    Ok(())
}

fn append_tag(out: &mut String, tag: &'static str, b: &ProjectionBudget) -> Result<(), ViewError> {
    b.bytes(tag.len())?;
    append(out, tag, b)
}

fn append_escaped(out: &mut String, text: &str, b: &ProjectionBudget) -> Result<(), ViewError> {
    let escaped = escape_bounded(text, b)?;
    append(out, &escaped, b)
}

impl Field for SafeFragment {
    fn read(value: MapValueRef<'_>, b: &ProjectionBudget) -> Result<Self, ViewError> {
        Self::from_node(Node::read(value, b)?)
    }

    fn write(&self, b: &ProjectionBudget) -> Result<Value, ViewError> {
        self.node.write(b)
    }
}

impl RenderField for SafeFragment {
    fn render(&self, b: &ProjectionBudget) -> Result<Dynamic, ViewError> {
        let mut output = String::new();
        self.render_into(&mut output, b)?;
        Ok(Dynamic(DynamicValue::SafeHtml(output)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;

    #[test]
    fn escaped_fragment_charges_each_output_byte_once() {
        let fragment = SafeFragment::emphasis("<&").expect("valid fragment");
        let expected = "<em>&lt;&amp;</em>";
        let budget = ProjectionBudget::new(Limits {
            bytes: expected.len(),
            ..Limits::default()
        });
        let mut output = String::new();
        fragment
            .render_into(&mut output, &budget)
            .expect("exact byte budget");
        assert_eq!(output, expected);
        assert_eq!(budget.remaining_bytes(), 0);
    }
}
