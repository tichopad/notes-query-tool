/// Reciprocal rank fusion for two independent candidate lists, using one-based ranks.
pub fn fuse(semantic_rank: Option<usize>, lexical_rank: Option<usize>) -> f64 {
    const RANK_OFFSET: f64 = 60.0;
    [semantic_rank, lexical_rank]
        .into_iter()
        .flatten()
        .map(|rank| 1.0 / (RANK_OFFSET + rank as f64))
        .sum()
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
}
