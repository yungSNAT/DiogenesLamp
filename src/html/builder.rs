// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! bs4's tree construction from the tokenizer's events.

use super::*;

pub(super) struct Builder {
    pub(super) nodes: Vec<Node>,
    pub(super) stack: Vec<usize>,
    /// How many elements of each name are on `stack` above the root.
    pub(super) open_counts: HashMap<String, usize>,
    pub(super) current_data: Vec<String>,
    pub(super) preserve_stack: Vec<usize>,
    pub(super) container_stack: Vec<usize>,
    /// bs4's `already_closed_empty_element` list, kept as a count per name:
    /// it only ever removes one occurrence of a name, so order is irrelevant.
    pub(super) already_closed_empty: HashMap<String, usize>,
}

impl Builder {
    fn name(&self, id: usize) -> &str {
        let element = self.nodes[id].kind.element();
        element
            .expect("the open-element stacks hold only elements")
            .0
    }

    fn current(&self) -> usize {
        *self.stack.last().unwrap_or(&0)
    }

    pub(super) fn end_data(&mut self, class: Option<StrKind>) {
        if self.current_data.is_empty() {
            return;
        }
        let mut data = self.current_data.concat();
        self.current_data.clear();
        if self.preserve_stack.is_empty() && data.chars().all(|c| " \n\t\x0c\r".contains(c)) {
            data = if data.contains('\n') {
                "\n".into()
            } else {
                " ".into()
            };
        }
        let mut kind = class.unwrap_or(StrKind::Navigable);
        if kind == StrKind::Navigable
            && let Some(&top) = self.container_stack.last()
            && let Some(k) = string_container(self.name(top))
        {
            kind = k;
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            kind: Kind::Text { text: data, kind },
            children: Vec::new(),
        });
        let parent = self.current();
        self.nodes[parent].children.push(id);
    }

    fn push_tag(&mut self, name: String, attrs: Vec<(String, String)>) -> usize {
        self.end_data(None);
        let id = self.nodes.len();
        let preserve = matches!(name.as_str(), "pre" | "textarea");
        let container = string_container(&name).is_some();
        match self.open_counts.get_mut(&name) {
            Some(count) => *count += 1,
            None => {
                self.open_counts.insert(name.clone(), 1);
            }
        }
        self.nodes.push(Node {
            kind: Kind::Element { name, attrs },
            children: Vec::new(),
        });
        let parent = self.current();
        self.nodes[parent].children.push(id);
        self.stack.push(id);
        if preserve {
            self.preserve_stack.push(id);
        }
        if container {
            self.container_stack.push(id);
        }
        id
    }

    /// Its one caller keeps the root on the stack.
    fn pop_tag(&mut self) {
        let Some(id) = self.stack.pop() else { return };
        if let Kind::Element { name, .. } = &self.nodes[id].kind
            && let Some(count) = self.open_counts.get_mut(name)
        {
            *count -= 1;
        }
        if self.preserve_stack.last() == Some(&id) {
            self.preserve_stack.pop();
        }
        if self.container_stack.last() == Some(&id) {
            self.container_stack.pop();
        }
    }

    fn pop_to_tag(&mut self, name: &str) {
        if self.open_counts.get(name).is_none_or(|&count| count == 0) {
            return;
        }
        while self.stack.len() > 1 {
            let top = self.current();
            let matched = self.name(top) == name;
            self.pop_tag();
            if matched {
                break;
            }
        }
    }

    fn soup_end_tag(&mut self, name: &str) {
        self.end_data(None);
        self.pop_to_tag(name);
    }

    pub(super) fn start_tag(
        &mut self,
        tag: &str,
        raw: Vec<(String, Option<String>)>,
        handle_empty: bool,
    ) {
        // A repeated attribute keeps its first position and its last value,
        // as bs4's dict does.
        let mut attrs: IndexMap<String, String> = IndexMap::with_capacity(raw.len());
        for (key, value) in raw {
            attrs.insert(key, value.unwrap_or_default());
        }
        self.push_tag(tag.to_string(), attrs.into_iter().collect());
        if handle_empty && VOID.contains(&tag) {
            self.end_tag(tag, false);
            *self
                .already_closed_empty
                .entry(tag.to_string())
                .or_default() += 1;
        }
    }

    pub(super) fn end_tag(&mut self, tag: &str, check_already_closed: bool) {
        if check_already_closed
            && let Some(count) = self.already_closed_empty.get_mut(tag)
            && *count > 0
        {
            *count -= 1;
        } else {
            self.soup_end_tag(tag);
        }
    }

    pub(super) fn data(&mut self, data: &str) {
        self.current_data.push(data.to_string());
    }

    pub(super) fn special(&mut self, data: &str, kind: StrKind) {
        self.end_data(None);
        self.data(data);
        self.end_data(Some(kind));
    }

    pub(super) fn charref(&mut self, name: &str) {
        let (hex, digits) = match name.strip_prefix(['x', 'X']) {
            Some(rest) => (true, rest),
            None => (false, name),
        };
        let radix = if hex { 16 } else { 10 };
        let whole = !digits.is_empty()
            && digits
                .chars()
                .all(|c| c.is_ascii() && (c as u8 as char).is_digit(radix));
        let (number, extra) = if whole {
            (big_number(digits, radix), String::new())
        } else {
            // _DECIMAL_REFERENCE_WITH_FOLLOWING_DATA: "^([0-9]+)(.*)", where
            // "." stops at a newline. Only a decimal reference cut off by the
            // end of input gets here (a hex one is all hex digits), and the
            // tokenizer passes it only after a leading digit, so the pattern
            // always matches and bs4's no-match case cannot occur.
            let lead = digits.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &digits[lead..];
            let line = rest.split('\n').next().unwrap_or("");
            (big_number(&digits[..lead], radix), line.to_string())
        };
        let text = numeric_character_reference(number);
        self.data(&text);
        self.data(&extra);
    }

    pub(super) fn entityref(&mut self, name: &str) {
        match lookup(pytables::BS4_ENTITIES, name) {
            Some(value) => self.data(value),
            None => self.data(&format!("&{name}")),
        }
    }
}
