/// Reciprocal rank fusion for two independent candidate lists, using one-based ranks.
pub fn fuse(semantic_rank: Option<usize>, lexical_rank: Option<usize>) -> f64 {
    const RANK_OFFSET: f64 = 60.0;
    [semantic_rank, lexical_rank]
        .into_iter()
        .flatten()
        .map(|rank| 1.0 / (RANK_OFFSET + rank as f64))
        .sum()
}

/// Fusion rules for ordering admitted candidates, compared in WS5
/// (docs/m3-retrieval.md). `RrfEqual` is the product default; the rest are
/// benchmark-only experiment arms.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Fusion {
    /// Equal-weight RRF: `1/(60+sem) + 1/(60+lex)`.
    #[default]
    RrfEqual,
    /// Semantic-weighted RRF: `2/(60+sem) + 1/(60+lex)`.
    RrfSemanticWeighted,
    /// Semantic rank decides; lexical-only candidates follow, by lexical rank.
    SemanticFirst,
}

impl Fusion {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "rrf-equal" => Some(Self::RrfEqual),
            "rrf-semantic-2x" => Some(Self::RrfSemanticWeighted),
            "semantic-first" => Some(Self::SemanticFirst),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::RrfEqual => "rrf-equal",
            Self::RrfSemanticWeighted => "rrf-semantic-2x",
            Self::SemanticFirst => "semantic-first",
        }
    }

    /// Fusion score; higher ranks first. Semantic-first shifts semantically
    /// admitted candidates above every lexical-only candidate.
    pub fn score(self, semantic_rank: Option<usize>, lexical_rank: Option<usize>) -> f64 {
        match self {
            Self::RrfEqual => fuse(semantic_rank, lexical_rank),
            Self::RrfSemanticWeighted => fuse(semantic_rank, None) * 2.0 + fuse(None, lexical_rank),
            Self::SemanticFirst => match semantic_rank {
                Some(rank) => 1.0 + fuse(Some(rank), None),
                None => fuse(None, lexical_rank),
            },
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::RrfEqual => {
                "equal-weight RRF (offset 60), lexical rank then passage ID break ties"
            }
            Self::RrfSemanticWeighted => {
                "semantic-weighted RRF (2:1, offset 60), lexical rank then passage ID break ties"
            }
            Self::SemanticFirst => {
                "semantic rank primary, lexical-only tail by lexical rank, passage ID breaks ties"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_lists_without_requiring_presence_in_both() {
        assert!(fuse(Some(3), Some(5)) > fuse(Some(1), None));
        assert!(fuse(None, Some(1)) > fuse(None, Some(2)));
        assert_eq!(fuse(Some(1), None), fuse(None, Some(1)));
        assert_eq!(fuse(None, None), 0.0);
    }

    #[test]
    fn parses_and_labels_every_arm() {
        for (name, arm) in [
            ("rrf-equal", Fusion::RrfEqual),
            ("rrf-semantic-2x", Fusion::RrfSemanticWeighted),
            ("semantic-first", Fusion::SemanticFirst),
        ] {
            assert_eq!(Fusion::parse(name), Some(arm));
            assert_eq!(arm.label(), name);
        }
        assert_eq!(Fusion::parse("rrf"), None);
        assert_eq!(Fusion::default(), Fusion::RrfEqual);
    }

    #[test]
    fn semantic_weighting_counts_semantic_rank_double() {
        let arm = Fusion::RrfSemanticWeighted;
        // Semantic rank 1 beats semantic rank 4 despite the lexical ranks.
        assert!(arm.score(Some(1), Some(4)) > arm.score(Some(4), Some(1)));
        // Equal-weight RRF ties that pair.
        assert_eq!(
            Fusion::RrfEqual.score(Some(1), Some(4)),
            Fusion::RrfEqual.score(Some(4), Some(1))
        );
        // Lexical evidence still counts.
        assert!(arm.score(Some(2), Some(1)) > arm.score(Some(2), None));
    }

    #[test]
    fn semantic_first_orders_by_semantic_rank_then_lexical_tail() {
        let arm = Fusion::SemanticFirst;
        assert!(arm.score(Some(2), None) > arm.score(Some(3), Some(1)));
        assert!(arm.score(Some(50), None) > arm.score(None, Some(1)));
        assert!(arm.score(None, Some(1)) > arm.score(None, Some(2)));
        assert_eq!(arm.score(None, None), 0.0);
    }
}
