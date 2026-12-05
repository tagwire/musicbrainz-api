//! The few XML constructs a submission body needs: elements, attributes
//! and text, escaped. Writing them directly avoids a dependency for a
//! handful of fixed shapes; responses are read as JSON (`fmt=json`).

/// Namespace of the MusicBrainz XML metadata.
const NAMESPACE: &str = "http://musicbrainz.org/ns/mmd-2.0#";

/// Writes an XML document. Element and attribute names are this crate's
/// constants; only text and attribute values come from the caller, and
/// they are escaped.
pub(super) struct XmlWriter {
    buf: String,
}

impl XmlWriter {
    /// A document opened with `<metadata>` in the MusicBrainz namespace.
    pub(super) fn metadata() -> Self {
        let mut w = Self {
            buf: String::from(r#"<?xml version="1.0" encoding="UTF-8"?>"#),
        };
        w.open("metadata", &[("xmlns", NAMESPACE)]);
        w
    }

    fn start(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.buf.push('<');
        self.buf.push_str(name);
        for (k, v) in attrs {
            self.buf.push(' ');
            self.buf.push_str(k);
            self.buf.push_str("=\"");
            escape_into(&mut self.buf, v, true);
            self.buf.push('"');
        }
    }

    pub(super) fn open(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.start(name, attrs);
        self.buf.push('>');
    }

    pub(super) fn empty(&mut self, name: &str, attrs: &[(&str, &str)]) {
        self.start(name, attrs);
        self.buf.push_str("/>");
    }

    pub(super) fn close(&mut self, name: &str) {
        self.buf.push_str("</");
        self.buf.push_str(name);
        self.buf.push('>');
    }

    /// `<name>text</name>`.
    pub(super) fn text_element(&mut self, name: &str, text: &str) {
        self.open(name, &[]);
        escape_into(&mut self.buf, text, false);
        self.close(name);
    }

    /// Closes `<metadata>` and returns the UTF-8 bytes.
    pub(super) fn finish(mut self) -> Vec<u8> {
        self.close("metadata");
        self.buf.into_bytes()
    }
}

/// Escapes text (`attribute: false`) and attribute values, so that a
/// parser reads back exactly `s`. Characters XML 1.0 forbids (most C0
/// controls) are dropped: no parser would accept them.
fn escape_into(out: &mut String, s: &str, attribute: bool) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // A parser turns a literal carriage return into a line feed,
            // and tabs and line breaks in an attribute value into spaces.
            '\r' => out.push_str("&#xD;"),
            '\t' if attribute => out.push_str("&#x9;"),
            '\n' if attribute => out.push_str("&#xA;"),
            '\t' | '\n' => out.push(c),
            c if c.is_control() && u32::from(c) < 0x20 => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use proptest::prelude::*;

    /// What a parser reads back: `s` without the characters XML forbids.
    fn allowed(s: &str) -> String {
        s.chars()
            .filter(|&c| {
                matches!(c, '\t' | '\n' | '\r')
                    || !(u32::from(c) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}')
            })
            .collect()
    }

    /// A parser normalises literal line breaks and tabs: they are written
    /// as character references where needed.
    #[test]
    fn line_breaks_and_tabs_read_back() {
        let s = "a\r\nb\tc\rd\ne";
        let mut w = XmlWriter::metadata();
        w.open("a", &[("v", s)]);
        w.text_element("t", s);
        w.close("a");
        let xml = String::from_utf8(w.finish()).unwrap();
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let a = doc.root_element().first_element_child().unwrap();
        assert_eq!(a.attribute("v"), Some(s));
        assert_eq!(a.first_element_child().unwrap().text(), Some(s));
    }

    proptest! {
        /// Any text, in an attribute and in an element: the document is
        /// well-formed and both read back as the text.
        #[test]
        fn any_text_reads_back(s in any::<String>()) {
            let mut w = XmlWriter::metadata();
            w.open("a", &[("v", &s)]);
            w.text_element("t", &s);
            w.close("a");
            let xml = String::from_utf8(w.finish()).unwrap();
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let a = doc.root_element().first_element_child().unwrap();
            let expected = allowed(&s);
            prop_assert_eq!(a.attribute("v").unwrap(), expected.as_str());
            let t = a.first_element_child().unwrap();
            prop_assert_eq!(t.text().unwrap_or_default(), expected.as_str());
        }
    }

    #[test]
    fn escapes_text_and_attributes() {
        let mut w = XmlWriter::metadata();
        w.open("a", &[("v", r#"x"<&>'"#)]);
        w.text_element("name", "rock & <roll>\u{0}\u{7}é");
        w.empty("b", &[]);
        w.close("a");
        let xml = String::from_utf8(w.finish()).unwrap();
        assert_eq!(
            xml,
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r##"<metadata xmlns="http://musicbrainz.org/ns/mmd-2.0#">"##,
                r#"<a v="x&quot;&lt;&amp;&gt;&apos;"><name>rock &amp; &lt;roll&gt;é</name><b/></a>"#,
                "</metadata>"
            )
        );
    }
}
