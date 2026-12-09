//! Line and list diffs for Edit with AI.

/// How a line differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    /// In both.
    Same,
    /// Only in the new text.
    Add,
    /// Only in the old text.
    Del,
}

/// One line of a diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    /// Kind.
    pub kind: DiffKind,
    /// The line, without its newline.
    pub text: String,
}

/// Line diff (longest common subsequence).
pub fn diff_lines(a: &str, b: &str) -> Vec<DiffLine> {
    let x: Vec<&str> = a.split('\n').collect();
    let y: Vec<&str> = b.split('\n').collect();
    let (n, m) = (x.len(), y.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if x[i] == y[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let line = |kind, t: &str| DiffLine {
        kind,
        text: t.to_string(),
    };
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if x[i] == y[j] {
            out.push(line(DiffKind::Same, x[i]));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(line(DiffKind::Del, x[i]));
            i += 1;
        } else {
            out.push(line(DiffKind::Add, y[j]));
            j += 1;
        }
    }
    out.extend(x[i..].iter().map(|t| line(DiffKind::Del, t)));
    out.extend(y[j..].iter().map(|t| line(DiffKind::Add, t)));
    out
}

/// Items only in `a` (removed) and only in `b` (added).
pub fn diff_list(a: &[String], b: &[String]) -> (Vec<String>, Vec<String>) {
    let only = |from: &[String], other: &[String]| {
        from.iter()
            .filter(|t| !other.contains(t))
            .cloned()
            .collect()
    };
    (only(a, b), only(b, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(d: &[DiffLine]) -> String {
        d.iter()
            .map(|l| match l.kind {
                DiffKind::Same => '=',
                DiffKind::Add => '+',
                DiffKind::Del => '-',
            })
            .collect()
    }

    #[test]
    fn marks_added_removed_and_kept_lines() {
        let d = diff_lines("a\nb\nc", "a\nx\nc\nd");
        assert_eq!(kinds(&d), "=-+=+");
        assert_eq!(d[1].text, "b");
        assert_eq!(d[2].text, "x");
        assert_eq!(kinds(&diff_lines("same", "same")), "=");
    }

    #[test]
    fn diffs_lists() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (removed, added) = diff_list(&s(&["Read", "Edit"]), &s(&["Read", "Bash"]));
        assert_eq!((removed, added), (s(&["Edit"]), s(&["Bash"])));
    }
}
