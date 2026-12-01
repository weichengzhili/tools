#[derive(Debug, Clone)]
pub struct Match<'a> {
    pub line_index: usize,
    pub line: &'a str,
}

pub fn search<'a>(lines: &'a [String], query: &str, case_sensitive: bool) -> Vec<Match<'a>> {
    if case_sensitive {
        return lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(query))
            .map(|(line_index, line)| Match {
                line_index,
                line,
            })
            .collect();
    }

    let needle = query.to_lowercase();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.to_lowercase().contains(&needle))
        .map(|(line_index, line)| Match {
            line_index,
            line,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<String> {
        vec![
            "Alpha line".to_string(),
            "beta target".to_string(),
            "BETA again".to_string(),
            "no match".to_string(),
        ]
    }

    #[test]
    fn case_insensitive_search_finds_all() {
        let sample = lines();
        let found = search(&sample, "beta", false);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].line_index, 1);
        assert_eq!(found[1].line_index, 2);
    }

    #[test]
    fn case_sensitive_search_respects_case() {
        let sample = lines();
        let found = search(&sample, "BETA", true);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line_index, 2);
    }

    #[test]
    fn no_match_returns_empty() {
        assert!(search(&lines(), "missing", false).is_empty());
    }
}
