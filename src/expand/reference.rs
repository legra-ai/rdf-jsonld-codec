//! RFC 3986 §5.2 reference resolution on unvalidated IRI references.

/// The five components of an IRI reference.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Reference<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: &'a str,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

impl<'a> Reference<'a> {
    pub(crate) fn parse(text: &'a str) -> Self {
        let (rest, fragment) = match text.split_once('#') {
            Some((rest, fragment)) => (rest, Some(fragment)),
            None => (text, None),
        };
        let (rest, query) = match rest.split_once('?') {
            Some((rest, query)) => (rest, Some(query)),
            None => (rest, None),
        };
        let (scheme, rest) = match rest.find(':') {
            Some(index)
                if index > 0
                    && rest[..index].starts_with(|c: char| c.is_ascii_alphabetic())
                    && rest[..index]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) =>
            {
                (Some(&rest[..index]), &rest[index + 1..])
            }
            _ => (None, rest),
        };
        let (authority, path) = match rest.strip_prefix("//") {
            Some(after) => {
                let end = after.find('/').unwrap_or(after.len());
                (Some(&after[..end]), &after[end..])
            }
            None => (None, rest),
        };
        Self {
            scheme,
            authority,
            path,
            query,
            fragment,
        }
    }

    /// Resolve this reference against `base` and recompose it.
    pub(crate) fn resolve(&self, base: &Reference<'_>) -> String {
        let (scheme, authority, path, query);
        if self.scheme.is_some() {
            scheme = self.scheme;
            authority = self.authority;
            path = remove_dot_segments(self.path);
            query = self.query;
        } else {
            scheme = base.scheme;
            if self.authority.is_some() {
                authority = self.authority;
                path = remove_dot_segments(self.path);
                query = self.query;
            } else {
                authority = base.authority;
                if self.path.is_empty() {
                    path = base.path.to_owned();
                    query = self.query.or(base.query);
                } else {
                    path = if self.path.starts_with('/') {
                        remove_dot_segments(self.path)
                    } else {
                        remove_dot_segments(&merge(base, self.path))
                    };
                    query = self.query;
                }
            }
        }
        let mut output = String::new();
        if let Some(scheme) = scheme {
            output.push_str(scheme);
            output.push(':');
        }
        if let Some(authority) = authority {
            output.push_str("//");
            output.push_str(authority);
        }
        output.push_str(&path);
        if let Some(query) = query {
            output.push('?');
            output.push_str(query);
        }
        if let Some(fragment) = self.fragment {
            output.push('#');
            output.push_str(fragment);
        }
        output
    }
}

fn merge(base: &Reference<'_>, path: &str) -> String {
    if base.authority.is_some() && base.path.is_empty() {
        return format!("/{path}");
    }
    match base.path.rfind('/') {
        Some(index) => format!("{}{path}", &base.path[..=index]),
        None => path.to_owned(),
    }
}

fn remove_dot_segments(path: &str) -> String {
    let mut input = path;
    let mut output = String::new();
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../") {
            input = rest;
        } else if let Some(rest) = input.strip_prefix("./") {
            input = rest;
        } else if input.starts_with("/./") {
            input = &input[2..];
        } else if input == "/." {
            input = "/";
        } else if input.starts_with("/../") || input == "/.." {
            input = if input == "/.." { "/" } else { &input[3..] };
            let cut = output.rfind('/').unwrap_or(0);
            output.truncate(cut);
        } else if input == "." || input == ".." {
            input = "";
        } else {
            let start = usize::from(input.starts_with('/'));
            let end = input[start..]
                .find('/')
                .map_or(input.len(), |index| index + start);
            output.push_str(&input[..end]);
            input = &input[end..];
        }
    }
    output
}
