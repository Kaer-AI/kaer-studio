//! Human-readable, stable ids. Agents address nodes by id, so ids are derived
//! from names ("Hana head" → "hana-head") and stay fixed after creation.

/// Lowercase ASCII slug: letters, digits and `-`; at most 40 chars; never empty.
pub fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(40));
    let mut dash = false;
    for ch in name.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if (c == '-' || c == '_' || c == ' ' || c == '.' || c == '/') && !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "node".into()
    } else {
        out
    }
}

/// True when `id` is acceptable as a caller-chosen id: 1–64 chars of `[A-Za-z0-9_-]`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && id != "camera"
}

/// `base`, or `base-2`, `base-3`… — the first one `exists` rejects.
pub fn unique_id(base: &str, exists: impl Fn(&str) -> bool) -> String {
    let base = if base == "camera" { "camera-node" } else { base };
    if !exists(base) {
        return base.to_string();
    }
    let mut i = 2u32;
    loop {
        let cand = format!("{base}-{i}");
        if !exists(&cand) {
            return cand;
        }
        i += 1;
    }
}

/// Id for a new node derived from `base` (a slug) that goes under `parent`:
///
/// - `base` when free;
/// - `base-2`, `base-3`… at the top level, or when a sibling (`is_sibling`: the
///   node holding `base` has the same parent) already has `base`;
/// - otherwise `{parent}-{base}` (then `-2`, `-3`…): a child never takes the
///   numbered ids its parent's siblings get, so a part named "lamp" inside group
///   `lamp-2` becomes `lamp-2-lamp`, leaving `lamp-3` for the next lamp.
///
/// Numeric bases and prefixed ids over 64 chars fall back to numbering.
pub fn child_id(base: &str, parent: Option<&str>, exists: impl Fn(&str) -> bool, is_sibling: impl Fn(&str) -> bool) -> String {
    let base = if base == "camera" { "camera-node" } else { base };
    if !exists(base) {
        return base.to_string();
    }
    match parent.filter(|p| !p.is_empty()) {
        Some(p) if !is_sibling(base) && !base.bytes().all(|b| b.is_ascii_digit()) && p.len() + 1 + base.len() <= 64 => {
            unique_id(&format!("{p}-{base}"), exists)
        }
        _ => unique_id(base, exists),
    }
}

/// Random short id with a prefix: `s_k3f9a2` (scenes), `p_…` (projects), `j_…` (jobs).
pub fn random_id(prefix: &str) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijkmnpqrstuvwxyz";
    let mut s = String::with_capacity(prefix.len() + 8);
    s.push_str(prefix);
    s.push('_');
    for _ in 0..7 {
        s.push(ALPHABET[fastrand::usize(..ALPHABET.len())] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Hana head"), "hana-head");
        assert_eq!(slugify("  !!  "), "node");
        assert_eq!(slugify("Sky / Clouds"), "sky-clouds");
    }

    #[test]
    fn uniques() {
        let taken = ["sky", "sky-2"];
        assert_eq!(unique_id("sky", |c| taken.contains(&c)), "sky-3");
        assert_eq!(unique_id("sea", |c| taken.contains(&c)), "sea");
    }

    #[test]
    fn child_ids() {
        // (id, parent of the node holding it)
        let taken = [("lamp", None), ("lamp-2", None), ("lamp-lamp", Some("lamp")), ("bulb", Some("lamp")), ("2", Some("lamp"))];
        let exists = |c: &str| taken.iter().any(|(t, _)| *t == c);
        let under = |p: Option<&'static str>| move |c: &str| taken.iter().any(|(t, tp)| *t == c && *tp == p);
        assert_eq!(child_id("sea", Some("lamp"), exists, under(Some("lamp"))), "sea");
        assert_eq!(child_id("lamp", Some("lamp-2"), exists, under(Some("lamp-2"))), "lamp-2-lamp");
        assert_eq!(child_id("lamp", Some("lamp"), exists, under(Some("lamp"))), "lamp-lamp-2");
        // a sibling already has it: count up like siblings do
        assert_eq!(child_id("bulb", Some("lamp"), exists, under(Some("lamp"))), "bulb-2");
        assert_eq!(child_id("bulb", Some("lamp-2"), exists, under(Some("lamp-2"))), "lamp-2-bulb");
        // top level, numbers and over-long prefixes count up
        assert_eq!(child_id("lamp", None, exists, under(None)), "lamp-3");
        assert_eq!(child_id("2", Some("lamp-2"), exists, under(Some("lamp-2"))), "2-2");
        // `{parent}-{base}` must fit in 64 chars (59 + 1 + 4 does, 60 + 1 + 4 does not)
        let (fits, long) = ("p".repeat(59), "p".repeat(60));
        assert_eq!(child_id("lamp", Some(&fits), exists, |_| false), format!("{fits}-lamp"));
        assert_eq!(child_id("lamp", Some(&long), exists, |_| false), "lamp-3");
        assert_eq!(child_id("camera", None, |c| c == "camera", |_| false), "camera-node");
    }
}
