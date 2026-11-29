//! XMP sidecars that Lightroom Classic reads: stars, colour label, pick flag.
//!
//! An existing sidecar is never rewritten. [`merge`] changes the bytes of the
//! values it sets (or adds them as attributes) and leaves everything else
//! exactly as it was: Develop settings, keywords, other programs' namespaces,
//! formatting. Before returning, it reads its own result back and refuses if
//! anything else differs.

use std::fmt;
use std::ops::Range;

use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};

const NS_RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const NS_XMP: &str = "http://ns.adobe.com/xap/1.0/";
const NS_XMP_DM: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";

/// Lightroom matches `xmp:Label` against the names in its active colour label
/// set, so the text has to be in the language of that set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LabelNames {
    #[default]
    Chinese,
    English,
}

impl LabelNames {
    /// The label text for one of [`crate::COLORS`].
    pub fn text(self, color: &str) -> Option<&'static str> {
        let (chinese, english) = match color {
            "red" => ("红色", "Red"),
            "yellow" => ("黄色", "Yellow"),
            "green" => ("绿色", "Green"),
            "blue" => ("蓝色", "Blue"),
            "purple" => ("紫色", "Purple"),
            _ => return None,
        };
        Some(match self {
            Self::Chinese => chinese,
            Self::English => english,
        })
    }
}

/// What FrameScout has to say about one photo. Only what is set is written;
/// a value the sidecar already has for anything else is left alone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidecarMarks {
    /// 1–5 stars.
    pub rating: Option<u8>,
    pub label: Option<String>,
    /// Kept: Lightroom's pick flag (read by Lightroom Classic 13.2 and later).
    pub picked: bool,
}

impl SidecarMarks {
    pub fn new(flag: i8, rating: u8, color: Option<&str>, names: LabelNames) -> Self {
        Self {
            rating: (1..=5).contains(&rating).then_some(rating),
            label: color
                .and_then(|color| names.text(color))
                .map(str::to_string),
            picked: flag == 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rating.is_none() && self.label.is_none() && !self.picked
    }

    fn properties(&self) -> Vec<Property> {
        let mut properties = Vec::new();
        if let Some(rating) = self.rating {
            properties.push(Property::new(NS_XMP, "xmp", "Rating", rating.to_string()));
        }
        if let Some(label) = &self.label {
            properties.push(Property::new(NS_XMP, "xmp", "Label", label.clone()));
        }
        if self.picked {
            properties.push(Property::new(NS_XMP_DM, "xmpDM", "pick", "1".into()));
            properties.push(Property::new(NS_XMP_DM, "xmpDM", "good", "true".into()));
        }
        properties
    }
}

struct Property {
    namespace: &'static str,
    prefix: &'static str,
    name: &'static str,
    value: String,
}

impl Property {
    fn new(
        namespace: &'static str,
        prefix: &'static str,
        name: &'static str,
        value: String,
    ) -> Self {
        Self {
            namespace,
            prefix,
            name,
            value,
        }
    }

    fn is(&self, namespace: Option<&str>, name: &str) -> bool {
        namespace == Some(self.namespace) && name == self.name
    }
}

/// Why a sidecar was left untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmpError {
    /// Not UTF-8 text (XMP may also be UTF-16, which is not handled).
    Encoding,
    /// Not well-formed XML.
    Malformed(String),
    /// XML without an `rdf:RDF` element.
    NotXmp,
    /// A shape this module does not edit, such as a rating written as a structure.
    Unsupported(&'static str),
}

impl XmpError {
    /// A short code for the interface.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Encoding => "encoding",
            Self::Malformed(_) => "malformed",
            Self::NotXmp => "not-xmp",
            Self::Unsupported(_) => "unsupported",
        }
    }
}

impl fmt::Display for XmpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encoding => write!(formatter, "the sidecar is not UTF-8 text"),
            Self::Malformed(detail) => write!(formatter, "the sidecar is not valid XML: {detail}"),
            Self::NotXmp => write!(formatter, "the file holds no XMP metadata"),
            Self::Unsupported(detail) => {
                write!(formatter, "the sidecar cannot be merged safely: {detail}")
            }
        }
    }
}

impl std::error::Error for XmpError {}

/// A sidecar for a photo that has none yet.
pub fn new_sidecar(marks: &SidecarMarks) -> String {
    let properties = marks.properties();
    let mut namespaces: Vec<(&str, &str)> = Vec::new();
    for property in &properties {
        if !namespaces.contains(&(property.prefix, property.namespace)) {
            namespaces.push((property.prefix, property.namespace));
        }
    }
    let mut text = String::from("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    text.push_str(concat!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"FrameScout ",
        env!("CARGO_PKG_VERSION"),
        "\">\n"
    ));
    text.push_str(" <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    text.push_str("  <rdf:Description rdf:about=\"\"");
    for (prefix, namespace) in namespaces {
        text.push_str(&format!("\n    xmlns:{prefix}=\"{namespace}\""));
    }
    for property in &properties {
        text.push_str(&format!(
            "\n   {}:{}=\"{}\"",
            property.prefix,
            property.name,
            escape(&property.value)
        ));
    }
    text.push_str("/>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n");
    text
}

/// Sets `marks` in an existing sidecar. `Ok(None)` means it already says so.
pub fn merge(existing: &str, marks: &SidecarMarks) -> Result<Option<String>, XmpError> {
    let properties = marks.properties();
    let document =
        Document::parse(existing).map_err(|error| XmpError::Malformed(error.to_string()))?;
    let rdf = document
        .descendants()
        .find(|node| node.has_tag_name((NS_RDF, "RDF")))
        .ok_or(XmpError::NotXmp)?;
    let descriptions: Vec<Node> = rdf
        .children()
        .filter(|node| node.has_tag_name((NS_RDF, "Description")))
        .collect();

    // Byte ranges of `existing` and what replaces them.
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut absent: Vec<&Property> = Vec::new();
    for property in &properties {
        let mut present = false;
        for description in &descriptions {
            for attribute in description.attributes() {
                if property.is(attribute.namespace(), attribute.name()) {
                    present = true;
                    if attribute.value() != property.value {
                        edits.push((attribute.range_value(), escape(&property.value)));
                    }
                }
            }
            for element in description.children().filter(|node| {
                node.is_element()
                    && property.is(node.tag_name().namespace(), node.tag_name().name())
            }) {
                present = true;
                if element.attributes().next().is_some()
                    || !element.children().all(|node| node.is_text())
                {
                    return Err(XmpError::Unsupported("a value is written as a structure"));
                }
                if element.text().unwrap_or_default() != property.value {
                    let name = qualified_name(existing, element)?;
                    edits.push((
                        element.range(),
                        format!("<{name}>{}</{name}>", escape(&property.value)),
                    ));
                }
            }
        }
        if !present {
            absent.push(property);
        }
    }
    if !absent.is_empty() {
        edits.push(match descriptions.first() {
            Some(description) => add_attributes(existing, *description, &absent)?,
            None => add_description(existing, rdf, &absent)?,
        });
    }
    if edits.is_empty() {
        return Ok(None);
    }

    edits.sort_by_key(|(range, _)| range.start);
    if edits.windows(2).any(|pair| pair[0].0.end > pair[1].0.start) {
        return Err(XmpError::Unsupported(
            "a value appears more than once in one place",
        ));
    }
    let mut merged = existing.to_string();
    for (range, replacement) in edits.into_iter().rev() {
        merged.replace_range(range, &replacement);
    }

    // The result must say what was asked and nothing else may have changed.
    let check = Document::parse(&merged)
        .map_err(|_| XmpError::Unsupported("the merged sidecar would not be valid XML"))?;
    let unchanged = inventory(&document, &properties) == inventory(&check, &properties);
    if !unchanged || !properties.iter().all(|property| says(&check, property)) {
        return Err(XmpError::Unsupported("merging would change other content"));
    }
    Ok(Some(merged))
}

/// The marks a sidecar holds for the properties this module writes, as text.
/// Used by tests and by callers that want to show what a sidecar says.
pub fn read_value(sidecar: &str, namespace: &str, name: &str) -> Option<String> {
    let document = Document::parse(sidecar).ok()?;
    values(&document, namespace, name).into_iter().next()
}

fn values(document: &Document, namespace: &str, name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for description in document
        .descendants()
        .filter(|node| node.has_tag_name((NS_RDF, "Description")))
    {
        found.extend(
            description
                .attributes()
                .filter(|attribute| {
                    attribute.namespace() == Some(namespace) && attribute.name() == name
                })
                .map(|attribute| attribute.value().to_string()),
        );
        found.extend(
            description
                .children()
                .filter(|node| node.has_tag_name((namespace, name)))
                .map(|node| node.text().unwrap_or_default().to_string()),
        );
    }
    found
}

fn says(document: &Document, property: &Property) -> bool {
    let values = values(document, property.namespace, property.name);
    !values.is_empty() && values.iter().all(|value| *value == property.value)
}

/// Everything in the document except the properties being set, in order, so
/// that two documents can be compared for "nothing else changed".
fn inventory(document: &Document, properties: &[Property]) -> Vec<String> {
    let is_target = |namespace: Option<&str>, name: &str| {
        properties
            .iter()
            .any(|property| property.is(namespace, name))
    };
    let mut entries = Vec::new();
    let mut skip_below: Option<Node> = None;
    for node in document.descendants() {
        if let Some(skipped) = skip_below {
            if node.ancestors().any(|ancestor| ancestor == skipped) {
                continue;
            }
            skip_below = None;
        }
        if node.is_element() {
            let tag = node.tag_name();
            let described = node
                .parent()
                .is_some_and(|parent| parent.has_tag_name((NS_RDF, "Description")));
            if described && is_target(tag.namespace(), tag.name()) {
                skip_below = Some(node);
                continue;
            }
            let is_description = node.has_tag_name((NS_RDF, "Description"));
            let mut attributes: Vec<String> = node
                .attributes()
                .filter(|attribute| {
                    !(is_description && is_target(attribute.namespace(), attribute.name()))
                })
                .map(|attribute| {
                    format!(
                        "{{{}}}{}={}",
                        attribute.namespace().unwrap_or_default(),
                        attribute.name(),
                        attribute.value()
                    )
                })
                .collect();
            attributes.sort();
            // A description holding nothing but the properties being set says
            // nothing else: adding one is not a change to other content.
            let bare = is_description
                && attributes
                    .iter()
                    .all(|attribute| attribute.starts_with(&format!("{{{NS_RDF}}}about=")))
                && node.children().all(|child| {
                    !child.is_element()
                        || is_target(child.tag_name().namespace(), child.tag_name().name())
                });
            if !bare {
                entries.push(format!(
                    "<{{{}}}{} {}>",
                    tag.namespace().unwrap_or_default(),
                    tag.name(),
                    attributes.join(" ")
                ));
            }
        } else if node.is_text() {
            let text = node.text().unwrap_or_default();
            if !text.trim().is_empty() {
                entries.push(format!("text:{text}"));
            }
        } else if node.is_comment() {
            entries.push(format!("comment:{}", node.text().unwrap_or_default()));
        } else if let Some(instruction) = node.pi() {
            entries.push(format!(
                "pi:{} {}",
                instruction.target,
                instruction.value.unwrap_or_default()
            ));
        }
    }
    entries
}

/// The element's name as written in the source, prefix included.
fn qualified_name<'a>(source: &'a str, element: Node) -> Result<&'a str, XmpError> {
    let rest = &source[element.range().start..];
    let rest = rest
        .strip_prefix('<')
        .ok_or(XmpError::Unsupported("unexpected element layout"))?;
    let end = rest
        .find(|character: char| character.is_whitespace() || character == '>' || character == '/')
        .ok_or(XmpError::Unsupported("unexpected element layout"))?;
    Ok(&rest[..end])
}

/// Where the element's start tag closes (`>` or `/>`), and whether it is `/>`.
fn start_tag_end(source: &str, element: Node) -> Result<(usize, bool), XmpError> {
    let start = element.range().start;
    let mut quote: Option<u8> = None;
    for (offset, byte) in source.as_bytes()[start..].iter().enumerate() {
        match (quote, byte) {
            (Some(open), byte) if *byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*byte),
            (None, b'>') => {
                let at = start + offset;
                let self_closing = source.as_bytes()[at - 1] == b'/';
                return Ok((if self_closing { at - 1 } else { at }, self_closing));
            }
            (None, _) => {}
        }
    }
    Err(XmpError::Unsupported("unexpected element layout"))
}

/// The prefix bound to `namespace` at `node`, or a declaration for a new one.
fn prefix_for(node: Node, property: &Property) -> (String, Option<String>) {
    let bound = node
        .namespaces()
        .filter(|declared| declared.uri() == property.namespace)
        .find_map(|declared| declared.name());
    if let Some(prefix) = bound {
        return (prefix.to_string(), None);
    }
    // The usual prefix, unless this document uses it for something else.
    let mut prefix = property.prefix.to_string();
    let mut attempt = 1;
    while node.lookup_namespace_uri(Some(&prefix)).is_some() {
        attempt += 1;
        prefix = format!("{}{attempt}", property.prefix);
    }
    let declaration = format!("xmlns:{prefix}=\"{}\"", property.namespace);
    (prefix, Some(declaration))
}

/// The attributes for `absent`, with any namespace declarations they need.
fn attributes_for(node: Node, absent: &[&Property]) -> Vec<String> {
    let mut declarations: Vec<String> = Vec::new();
    let mut attributes: Vec<String> = Vec::new();
    for property in absent {
        let (prefix, declaration) = prefix_for(node, property);
        if let Some(declaration) = declaration {
            if !declarations.contains(&declaration) {
                declarations.push(declaration);
            }
        }
        attributes.push(format!(
            "{prefix}:{}=\"{}\"",
            property.name,
            escape(&property.value)
        ));
    }
    declarations.extend(attributes);
    declarations
}

/// Adds the absent properties as attributes of an existing description.
fn add_attributes(
    source: &str,
    description: Node,
    absent: &[&Property],
) -> Result<(Range<usize>, String), XmpError> {
    let (at, _) = start_tag_end(source, description)?;
    let tag = &source[description.range().start..at];
    // Follow the tag's own layout: one attribute per line, or all on one.
    let separator = match tag.rfind('\n') {
        Some(line) => {
            let indent: String = tag[line + 1..]
                .chars()
                .take_while(|character| *character == ' ' || *character == '\t')
                .collect();
            let newline = if tag[..line].ends_with('\r') {
                "\r\n"
            } else {
                "\n"
            };
            format!("{newline}{indent}")
        }
        None => " ".to_string(),
    };
    let trimmed = tag.trim_end().len();
    let insert_at = description.range().start + trimmed;
    let added: String = attributes_for(description, absent)
        .iter()
        .map(|attribute| format!("{separator}{attribute}"))
        .collect();
    Ok((insert_at..insert_at, added))
}

/// Adds a description holding the absent properties to an `rdf:RDF` that has none.
fn add_description(
    source: &str,
    rdf: Node,
    absent: &[&Property],
) -> Result<(Range<usize>, String), XmpError> {
    let (_, self_closing) = start_tag_end(source, rdf)?;
    let name = qualified_name(source, rdf)?;
    let (Some((prefix, _)), false) = (name.split_once(':'), self_closing) else {
        return Err(XmpError::Unsupported(
            "an empty or unprefixed rdf:RDF element",
        ));
    };
    let close = source[..rdf.range().end]
        .rfind("</")
        .ok_or(XmpError::Unsupported("unexpected element layout"))?;
    let attributes = attributes_for(rdf, absent).join(" ");
    Ok((
        close..close,
        format!("<{prefix}:Description {prefix}:about=\"\" {attributes}/>\n"),
    ))
}

fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(flag: i8, rating: u8, color: Option<&str>) -> SidecarMarks {
        SidecarMarks::new(flag, rating, color, LabelNames::English)
    }

    fn rating(sidecar: &str) -> Option<String> {
        read_value(sidecar, NS_XMP, "Rating")
    }

    fn label(sidecar: &str) -> Option<String> {
        read_value(sidecar, NS_XMP, "Label")
    }

    fn pick(sidecar: &str) -> Option<String> {
        read_value(sidecar, NS_XMP_DM, "pick")
    }

    /// As Lightroom Classic writes one: attributes, Develop settings, keywords
    /// in two forms, plus a namespace FrameScout has never heard of.
    const LIGHTROOM: &str = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\r
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Adobe XMP Core 7.0-c000 1.000000, 0000/00/00-00:00:00        \">\r
 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\r
  <rdf:Description rdf:about=\"\"\r
    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\r
    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\r
    xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"\r
    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\r
    xmlns:acme=\"https://example.com/acme/1.0/\"\r
   xmp:Rating=\"2\"\r
   xmp:ModifyDate=\"2026-03-13T14:03:22+08:00\"\r
   crs:Exposure2012=\"+0.35\"\r
   crs:HasSettings=\"True\"\r
   acme:Secret=\"keep > me &amp; mine\">\r
   <dc:subject>\r
    <rdf:Bag>\r
     <rdf:li>Shanghai GP</rdf:li>\r
     <rdf:li>车手</rdf:li>\r
    </rdf:Bag>\r
   </dc:subject>\r
   <lr:hierarchicalSubject>\r
    <rdf:Bag>\r
     <rdf:li>F1|Shanghai GP</rdf:li>\r
    </rdf:Bag>\r
   </lr:hierarchicalSubject>\r
   <acme:Notes rdf:parseType=\"Resource\"><acme:By>pit wall</acme:By></acme:Notes>\r
  </rdf:Description>\r
 </rdf:RDF>\r
</x:xmpmeta>\r
                                                                                \r
<?xpacket end=\"w\"?>";

    #[test]
    fn a_new_sidecar_says_what_was_marked_and_nothing_more() {
        let sidecar = new_sidecar(&SidecarMarks::new(1, 4, Some("red"), LabelNames::Chinese));
        assert_eq!(rating(&sidecar).as_deref(), Some("4"));
        assert_eq!(label(&sidecar).as_deref(), Some("红色"));
        assert_eq!(pick(&sidecar).as_deref(), Some("1"));
        assert_eq!(
            read_value(&sidecar, NS_XMP_DM, "good").as_deref(),
            Some("true")
        );

        let stars_only = new_sidecar(&marks(0, 3, None));
        assert_eq!(rating(&stars_only).as_deref(), Some("3"));
        assert_eq!(label(&stars_only), None);
        assert_eq!(pick(&stars_only), None);
        assert!(!stars_only.contains("xmpDM"));
        // Merging the same marks into it changes nothing.
        assert_eq!(merge(&stars_only, &marks(0, 3, None)), Ok(None));
    }

    #[test]
    fn merging_keeps_keywords_develop_settings_and_unknown_fields() {
        let merged = merge(LIGHTROOM, &marks(1, 5, Some("green")))
            .unwrap()
            .unwrap();
        assert_eq!(rating(&merged).as_deref(), Some("5"));
        assert_eq!(label(&merged).as_deref(), Some("Green"));
        assert_eq!(pick(&merged).as_deref(), Some("1"));

        // Every original line is still there, byte for byte, except the rating
        // (the tag's closing bracket now follows the added attributes).
        for line in LIGHTROOM.lines() {
            if line.contains("xmp:Rating") {
                assert!(merged.contains("   xmp:Rating=\"5\"\r\n"));
            } else {
                assert!(merged.contains(line.trim_end_matches('>')), "lost: {line}");
            }
        }
        // Taking the additions back out gives the original file.
        let added = concat!(
            "\r\n   xmlns:xmpDM=\"http://ns.adobe.com/xmp/1.0/DynamicMedia/\"",
            "\r\n   xmp:Label=\"Green\"",
            "\r\n   xmpDM:pick=\"1\"",
            "\r\n   xmpDM:good=\"true\""
        );
        assert!(merged.contains(added), "{merged}");
        let restored = merged
            .replace(added, "")
            .replace("xmp:Rating=\"5\"", "xmp:Rating=\"2\"");
        assert_eq!(restored, LIGHTROOM);
    }

    #[test]
    fn unset_marks_leave_existing_values_alone() {
        // No stars given in FrameScout: the sidecar's two stars stay.
        let merged = merge(LIGHTROOM, &marks(0, 0, Some("blue")))
            .unwrap()
            .unwrap();
        assert_eq!(rating(&merged).as_deref(), Some("2"));
        assert_eq!(label(&merged).as_deref(), Some("Blue"));
        assert_eq!(pick(&merged), None);
        // Nothing to say at all: nothing to do.
        assert_eq!(merge(LIGHTROOM, &SidecarMarks::default()), Ok(None));
        assert_eq!(merge(LIGHTROOM, &marks(0, 2, None)), Ok(None));
    }

    #[test]
    fn values_written_as_elements_are_changed_in_place() {
        let sidecar = "<x:xmpmeta xmlns:x='adobe:ns:meta/'>\n<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\n <rdf:Description rdf:about='' xmlns:xap='http://ns.adobe.com/xap/1.0/' xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/'>\n  <xap:Rating>1</xap:Rating>\n  <xap:Label>Tom &amp; Jerry</xap:Label>\n  <photoshop:Urgency>3</photoshop:Urgency>\n </rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n";
        let merged = merge(sidecar, &marks(1, 4, Some("yellow")))
            .unwrap()
            .unwrap();
        // The file's own prefix and element form are kept.
        assert!(merged.contains("<xap:Rating>4</xap:Rating>"));
        assert!(merged.contains("<xap:Label>Yellow</xap:Label>"));
        assert!(merged.contains("<photoshop:Urgency>3</photoshop:Urgency>"));
        // What was missing is added in the tag's own style, on one line.
        assert!(merged.contains(
            "xmlns:photoshop='http://ns.adobe.com/photoshop/1.0/' xmlns:xmpDM=\"http://ns.adobe.com/xmp/1.0/DynamicMedia/\" xmpDM:pick=\"1\" xmpDM:good=\"true\">"
        ));
        assert_eq!(rating(&merged).as_deref(), Some("4"));
        assert_eq!(pick(&merged).as_deref(), Some("1"));
    }

    #[test]
    fn a_sidecar_without_a_description_or_with_an_empty_one_gets_the_marks() {
        let empty = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n</rdf:RDF></x:xmpmeta>";
        let merged = merge(empty, &marks(0, 3, None)).unwrap().unwrap();
        assert_eq!(rating(&merged).as_deref(), Some("3"));
        assert!(merged.starts_with("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF"));

        let self_closing = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" dc:format=\"image/x-canon-cr3\" /></rdf:RDF></x:xmpmeta>";
        let merged = merge(self_closing, &marks(0, 5, Some("purple")))
            .unwrap()
            .unwrap();
        assert_eq!(rating(&merged).as_deref(), Some("5"));
        assert_eq!(label(&merged).as_deref(), Some("Purple"));
        assert!(merged.contains("dc:format=\"image/x-canon-cr3\" xmlns:xmp="));
        assert!(merged.ends_with("xmp:Label=\"Purple\" /></rdf:RDF></x:xmpmeta>"));
    }

    #[test]
    fn a_prefix_used_for_something_else_is_not_reused() {
        let sidecar = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmp=\"https://example.com/not-adobe/\" xmp:Rating=\"9\"/></rdf:RDF>";
        let merged = merge(sidecar, &marks(0, 3, None)).unwrap().unwrap();
        assert!(merged.contains("xmp:Rating=\"9\""));
        assert!(merged.contains("xmlns:xmp2=\"http://ns.adobe.com/xap/1.0/\" xmp2:Rating=\"3\""));
        assert_eq!(rating(&merged).as_deref(), Some("3"));
    }

    #[test]
    fn files_that_cannot_be_merged_safely_are_refused() {
        let wanted = marks(1, 5, Some("red"));
        assert!(matches!(
            merge("<x:xmpmeta><rdf:RDF>", &wanted),
            Err(XmpError::Malformed(_))
        ));
        assert_eq!(
            merge("<catalog><photo rating=\"3\"/></catalog>", &wanted),
            Err(XmpError::NotXmp)
        );
        // A rating written as a structure is not something to guess about.
        let structured = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"><xmp:Rating rdf:parseType=\"Resource\"><rdf:value>3</rdf:value></xmp:Rating></rdf:Description></rdf:RDF>";
        assert!(matches!(
            merge(structured, &wanted),
            Err(XmpError::Unsupported(_))
        ));
    }

    #[test]
    fn label_names_follow_the_chosen_language() {
        for (color, chinese, english) in [
            ("red", "红色", "Red"),
            ("yellow", "黄色", "Yellow"),
            ("green", "绿色", "Green"),
            ("blue", "蓝色", "Blue"),
            ("purple", "紫色", "Purple"),
        ] {
            assert_eq!(LabelNames::Chinese.text(color), Some(chinese));
            assert_eq!(LabelNames::English.text(color), Some(english));
        }
        assert_eq!(LabelNames::English.text("orange"), None);
        assert!(SidecarMarks::new(0, 0, None, LabelNames::Chinese).is_empty());
        assert!(SidecarMarks::new(-1, 0, None, LabelNames::Chinese).is_empty());
        assert!(!SidecarMarks::new(1, 0, None, LabelNames::Chinese).is_empty());
    }
}
