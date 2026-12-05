//! Line-based edit of `ansible.cfg` that keeps comments and layout.

/// `text` with `[defaults] collections_path = value`, every other line
/// kept as it was. Any `collections_path` / `collections_paths` in
/// `[defaults]` (with its continuation lines) is replaced; a missing
/// `[defaults]` section is added at the top.
pub fn set_collections_path(text: &str, value: &str) -> String {
    let new = format!("collections_path = {value}");
    let lines: Vec<&str> = text.lines().collect();
    let Some(header) = lines.iter().position(|l| l.trim() == "[defaults]") else {
        let mut out = format!("[defaults]\n{new}\n");
        if !text.trim().is_empty() {
            out.push('\n');
            out.push_str(text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
        }
        return out;
    };
    let mut out: Vec<String> = lines[..=header].iter().map(|l| (*l).to_owned()).collect();
    let mut placed = false;
    let mut skipping = false;
    let mut in_section = true;
    for l in &lines[header + 1..] {
        let trimmed = l.trim();
        let indented = l.starts_with([' ', '\t']);
        if in_section && !indented && trimmed.starts_with('[') {
            if !placed {
                out.insert(header + 1, new.clone());
                placed = true;
            }
            in_section = false;
        }
        if in_section {
            if skipping && indented && !trimmed.is_empty() {
                continue;
            }
            skipping = false;
            if !indented && is_path_key(trimmed) {
                skipping = true;
                if !placed {
                    out.push(new.clone());
                    placed = true;
                }
                continue;
            }
        }
        out.push((*l).to_owned());
    }
    if !placed {
        out.insert(header + 1, new);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

fn is_path_key(line: &str) -> bool {
    if line.starts_with(['#', ';']) {
        return false;
    }
    let Some(i) = line.find(['=', ':']) else {
        return false;
    };
    let key = line[..i].trim().to_lowercase();
    key == "collections_path" || key == "collections_paths"
}
