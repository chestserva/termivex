//! Zero-dependency fuzzy subsequence matcher & scorer for the Command Palette (`Ctrl/Cmd+K`).

/// Compute a fuzzy match score for `query` against `haystack`.
/// Returns `Some(score)` (higher is better) if all query characters appear in order,
/// or `None` if no subsequence match exists. Empty query matches with score `0`.
pub fn fuzzy_score(query: &str, haystack: &str) -> Option<i64> {
    let q_trim = query.trim();
    if q_trim.is_empty() {
        return Some(0);
    }

    let q_chars: Vec<char> = q_trim.to_lowercase().chars().collect();
    let h_chars: Vec<char> = haystack.to_lowercase().chars().collect();
    let h_orig: Vec<char> = haystack.chars().collect();

    if q_chars.len() > h_chars.len() {
        return None;
    }

    // Fast exact substring bonus check
    let h_lower: String = h_chars.iter().collect();
    let q_lower: String = q_chars.iter().collect();
    let exact_substr_bonus = if h_lower == q_lower {
        500
    } else if h_lower.starts_with(&q_lower) {
        300
    } else if h_lower.contains(&q_lower) {
        150
    } else {
        0
    };

    let mut score: i64 = exact_substr_bonus;
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;

    for (hi, &hc) in h_chars.iter().enumerate() {
        if qi < q_chars.len() && hc == q_chars[qi] {
            score += 10;

            // Consecutive match bonus
            if let Some(prev) = prev_match {
                if hi == prev + 1 {
                    score += 18;
                } else {
                    score -= ((hi - prev - 1) as i64).min(8);
                }
            } else if hi == 0 {
                // Start-of-string bonus
                score += 25;
            }

            // Word-boundary / camelCase bonus
            if hi > 0 {
                let prev_ch = h_orig[hi - 1];
                let cur_orig = h_orig[hi];
                if matches!(prev_ch, ' ' | '-' | '_' | '/' | '.' | '@' | ':')
                    || (prev_ch.is_lowercase() && cur_orig.is_uppercase())
                {
                    score += 16;
                }
            }

            prev_match = Some(hi);
            qi += 1;
        }
    }

    if qi == q_chars.len() {
        // Prefer shorter titles on ties
        score -= (h_chars.len() as i64) / 4;
        Some(score)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_prefix_and_word_boundary_matches_above_scattered_subsequences() {
        let s_exact = fuzzy_score("prod", "prod").unwrap();
        let s_prefix = fuzzy_score("prod", "prod-api-01").unwrap();
        let s_boundary = fuzzy_score("pa", "prod-api-01").unwrap();
        let s_scattered = fuzzy_score("pa", "p___x___a").unwrap();

        assert!(s_exact > s_prefix);
        assert!(s_boundary > s_scattered);
        assert!(fuzzy_score("zzz", "prod-api-01").is_none());
        assert_eq!(fuzzy_score("", "anything"), Some(0));
    }
}
