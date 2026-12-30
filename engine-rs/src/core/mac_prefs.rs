//! The saved sign-in on macOS: Java's user preferences (`Preferences.userRoot()`), where supabase-kt
//! keeps it. They are the `com.apple.java.util.prefs` defaults domain, with the root node's values in the
//! dictionary under "/". Read and written with `defaults`, so the token never appears on a command line.
//! Not tried on a Mac.

use std::io::Write;
use std::process::{Command, Stdio};

use quick_xml::events::Event;

use super::supabase::SessionStore;

const DOMAIN: &str = "com.apple.java.util.prefs";
const ROOT_NODE: &str = "/";

/// One element of an XML property list. Everything is kept, so writing back changes only what was set.
#[derive(Clone, Debug, Default, PartialEq)]
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn new(name: &str, text: &str) -> Self {
        Self { name: name.into(), text: text.into(), children: Vec::new() }
    }

    fn is_container(&self) -> bool {
        matches!(self.name.as_str(), "plist" | "dict" | "array")
    }

    /// The position of `key` in a dictionary; its value follows it.
    fn position(&self, key: &str) -> Option<usize> {
        (0..self.children.len().saturating_sub(1))
            .find(|&i| self.children[i].name == "key" && self.children[i].text == key)
    }

    fn get(&self, key: &str) -> Option<&Node> {
        self.position(key).map(|i| &self.children[i + 1])
    }

    fn set(&mut self, key: &str, value: Node) {
        match self.position(key) {
            Some(i) => self.children[i + 1] = value,
            None => {
                self.children.push(Node::new("key", key));
                self.children.push(value);
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some(i) = self.position(key) {
            self.children.drain(i..i + 2);
        }
    }
}

/// The top dictionary of the document; None when this is not a property list.
fn parse(xml: &str) -> Option<Node> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack = vec![Node::default()];
    loop {
        match reader.read_event().ok()? {
            Event::Start(start) => stack.push(Node::new(std::str::from_utf8(start.name().as_ref()).ok()?, "")),
            Event::Empty(empty) => {
                let node = Node::new(std::str::from_utf8(empty.name().as_ref()).ok()?, "");
                stack.last_mut()?.children.push(node);
            }
            Event::Text(text) => {
                let text = text.unescape().ok()?;
                stack.last_mut()?.text.push_str(&text);
            }
            Event::CData(data) => {
                let data = data.into_inner();
                stack.last_mut()?.text.push_str(std::str::from_utf8(&data).ok()?);
            }
            Event::End(_) => {
                let node = stack.pop()?;
                stack.last_mut()?.children.push(node);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return None;
    }
    let plist = stack.pop()?.children.into_iter().find(|n| n.name == "plist")?;
    plist.children.into_iter().find(|n| n.name == "dict")
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // A literal carriage return would be read back as a line feed.
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

fn write_node(node: &Node, out: &mut String) {
    out.push('<');
    out.push_str(&node.name);
    out.push('>');
    if node.is_container() {
        node.children.iter().for_each(|child| write_node(child, out));
    } else {
        escape(&node.text, out);
    }
    out.push_str("</");
    out.push_str(&node.name);
    out.push('>');
}

fn serialize(top: &Node) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">");
    write_node(top, &mut out);
    out.push_str("</plist>\n");
    out
}

fn value_of(top: &Node, key: &str) -> Option<String> {
    top.get(ROOT_NODE)?.get(key).filter(|v| v.name == "string" && !v.text.trim().is_empty()).map(|v| v.text.clone())
}

/// None removes the value. The older "session" name goes either way.
fn put_value(top: &mut Node, key: &str, legacy_key: &str, value: Option<&str>) {
    let mut root = top.get(ROOT_NODE).filter(|n| n.name == "dict").cloned().unwrap_or_else(|| Node::new("dict", ""));
    root.remove(legacy_key);
    match value {
        Some(value) => root.set(key, Node::new("string", value)),
        None => root.remove(key),
    }
    top.set(ROOT_NODE, root);
}

fn export() -> Option<Node> {
    let output = Command::new("/usr/bin/defaults")
        .args(["export", DOMAIN, "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse(std::str::from_utf8(&output.stdout).ok()?)
}

fn import(top: &Node) -> std::io::Result<()> {
    let mut child = Command::new("/usr/bin/defaults")
        .args(["import", DOMAIN, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Dropping the pipe ends the input.
    let written = match child.stdin.take() {
        Some(mut input) => input.write_all(serialize(top).as_bytes()),
        None => Ok(()),
    };
    let status = child.wait()?;
    written?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("defaults import failed"))
    }
}

pub struct JavaPlistSessionStore {
    key: String,
    legacy_key: String,
    /// One read-change-write at a time.
    lock: parking_lot::Mutex<()>,
}

impl JavaPlistSessionStore {
    pub fn new(key: String, legacy_key: &str) -> Self {
        Self { key, legacy_key: legacy_key.into(), lock: parking_lot::Mutex::new(()) }
    }

    fn put(&self, value: Option<&str>) {
        let _guard = self.lock.lock();
        // Importing replaces the whole domain, so nothing is written unless it was read first.
        let Some(mut top) = export() else {
            super::log::line("Auth", "The saved sign-in could not be updated: the preferences could not be read");
            return;
        };
        put_value(&mut top, &self.key, &self.legacy_key, value);
        if let Err(error) = import(&top) {
            super::log::line("Auth", &format!("The saved sign-in could not be updated: {error}"));
        }
    }
}

impl SessionStore for JavaPlistSessionStore {
    fn load(&self) -> Option<String> {
        let _guard = self.lock.lock();
        let top = export()?;
        value_of(&top, &self.key).or_else(|| value_of(&top, &self.legacy_key))
    }
    fn save(&self, session_json: &str) {
        self.put(Some(session_json));
    }
    fn clear(&self) {
        self.put(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_keeps_every_other_preference() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>/</key>\n\t<dict>\n\t\t<key>com/</key>\n\t\t<dict/>\n\t\t<key>session</key>\n\t\t<string>old &amp; gone</string>\n\t\t<key>other</key>\n\t\t<string>  kept &lt; </string>\n\t</dict>\n\t<key>flag</key>\n\t<true/>\n</dict>\n</plist>\n";
        let mut top = parse(xml).unwrap();
        assert_eq!(value_of(&top, "session").as_deref(), Some("old & gone"));
        put_value(&mut top, "sb-x-session", "session", Some("{\"a\":\"<b>\"}"));
        let again = parse(&serialize(&top)).unwrap();
        assert_eq!(value_of(&again, "sb-x-session").as_deref(), Some("{\"a\":\"<b>\"}"));
        assert_eq!(value_of(&again, "session"), None);
        assert_eq!(value_of(&again, "other").as_deref(), Some("  kept < "));
        assert_eq!(again.get("flag").map(|n| n.name.as_str()), Some("true"));
        assert!(again.get("/").unwrap().get("com/").is_some());
    }
}
