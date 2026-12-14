//! Deterministic controlled embedder for scale measurements (M2 WS5b).
//!
//! Swaps the pinned E5 model for vectors derived from the SHA-256 of the
//! effective input text, so bench runs are model-free, fast, and memory-flat
//! while corpus scaling is isolated. The vectors are synthetic: quality claims
//! are excluded from controlled runs by construction.
//!
//! Also applies a dataset's `mutations.json` plan to in-memory sources — the
//! bench-level equivalent of `scripts/scale-corpus.mjs --mutate` on the corpus
//! directory, since the bench syncs from loaded sources, not the filesystem.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use nqt_core::dataset::DatasetSource;
use nqt_core::{Source, source_revision};
use nqt_local::Embedder;
use serde::Deserialize;

pub const DIMENSIONS: usize = 384;

/// Embeds by hashing the effective input text. Declares every passage input
/// to fit, so sources stay whole and chunking contributes no split decisions.
#[derive(Debug, Default)]
pub struct ControlledEmbedder;

impl ControlledEmbedder {
    pub fn new() -> Self {
        Self
    }
}

impl Embedder for ControlledEmbedder {
    fn fits_passage(&mut self, _input: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn embed_passages(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Ok(inputs
            .iter()
            .map(|input| controlled_vector(input))
            .collect())
    }

    fn embed_query(&mut self, input: &str) -> Result<Vec<f32>, String> {
        Ok(controlled_vector(input))
    }
}

/// One L2-normalized vector expanded from the SHA-256 of the effective input.
fn controlled_vector(input: &str) -> Vec<f32> {
    let digest = sha256(input.as_bytes());
    let mut vector: Vec<f32> = digest
        .iter()
        .cycle()
        .take(DIMENSIONS)
        .map(|&byte| (f32::from(byte) - 127.5) / 127.5)
        .collect();
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if !norm.is_finite() || norm == 0.0 {
        // Deterministic fallback; effectively unreachable for SHA-256 output.
        vector.fill(0.0);
        vector[0] = 1.0;
        return vector;
    }
    for value in &mut vector {
        *value /= norm;
    }
    vector
}

/// Minimal SHA-256 (FIPS 180-4), kept local so the bench gains no dependency.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for block in message.as_chunks::<64>().0 {
        let mut words = [0u32; 64];
        for (index, word) in block.as_chunks::<4>().0.iter().enumerate() {
            words[index] = u32::from_be_bytes(*word);
        }
        for index in 16..64 {
            let s0 = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let s1 = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(s0)
                .wrapping_add(words[index - 7])
                .wrapping_add(s1);
        }
        let mut v = state;
        for index in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let choice = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(K[index])
                .wrapping_add(words[index]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let majority = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(majority);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (state, value) in state.iter_mut().zip(v) {
            *state = state.wrapping_add(value);
        }
    }

    let mut digest = [0u8; 32];
    for (chunk, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *chunk = word.to_be_bytes();
    }
    digest
}

#[derive(Debug, Deserialize)]
pub struct MutationPlan {
    #[serde(default)]
    pub operations: Vec<Mutation>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Mutation {
    Append { path: String, text: String },
    Move { from: String, to: String },
    Delete { path: String },
    Add { path: String, text: String },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MutationSummary {
    pub appended: u64,
    pub moved: u64,
    pub deleted: u64,
    pub added: u64,
}

/// Reads `<dir>/mutations.json`; `None` when the dataset plans no mutations.
pub fn load_mutation_plan(dir: &Path) -> Result<Option<MutationPlan>> {
    let path = dir.join("mutations.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .with_context(|| format!("parsing {}", path.display()))
}

/// Applies the plan to loaded sources. Mirrors the filesystem script: appends
/// change content, moves change only the source id, deletes and additions
/// adjust membership.
pub fn apply_mutations(
    sources: &mut BTreeMap<String, DatasetSource>,
    plan: &MutationPlan,
) -> Result<MutationSummary> {
    let mut summary = MutationSummary::default();
    for operation in &plan.operations {
        match operation {
            Mutation::Append { path, text } => {
                let entry = sources.get_mut(path).with_context(|| {
                    format!("append target {path:?} is not a loaded corpus source")
                })?;
                entry.source.text.push_str(text);
                entry.revision = source_revision(&entry.source.text);
                summary.appended += 1;
            }
            Mutation::Move { from, to } => {
                let mut entry = sources.remove(from).with_context(|| {
                    format!("move source {from:?} is not a loaded corpus source")
                })?;
                ensure!(
                    !sources.contains_key(to),
                    "move target {to:?} already exists"
                );
                entry.source.id = to.clone();
                sources.insert(to.clone(), entry);
                summary.moved += 1;
            }
            Mutation::Delete { path } => {
                ensure!(
                    sources.remove(path).is_some(),
                    "delete target {path:?} is not a loaded corpus source"
                );
                summary.deleted += 1;
            }
            Mutation::Add { path, text } => {
                if sources.contains_key(path) {
                    bail!("add target {path:?} already exists");
                }
                sources.insert(
                    path.clone(),
                    DatasetSource {
                        source: Source {
                            id: path.clone(),
                            text: text.clone(),
                        },
                        revision: source_revision(text),
                    },
                );
                summary.added += 1;
            }
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn hex(digest: &[u8]) -> String {
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn sha256_matches_known_answers() {
        // FIPS 180-4 test vectors, including the 56-byte padding boundary.
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            )),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
    }

    #[test]
    fn vectors_are_deterministic_and_distinct() {
        let first = controlled_vector("passage input");
        let again = controlled_vector("passage input");
        assert_eq!(first, again, "same text must give the same vector");

        let other = controlled_vector("passage input ");
        assert_ne!(first, other, "different texts must give different vectors");
        assert_ne!(first, controlled_vector("Passage input"));
    }

    #[test]
    fn vectors_have_384_unit_normalized_dimensions() {
        for input in ["", "x", "NQ-00760", "mnohem delší vstup se diakritikou"] {
            let vector = controlled_vector(input);
            assert_eq!(vector.len(), DIMENSIONS);
            let norm: f32 = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-6, "norm {norm} for {input:?}");
            assert!(vector.iter().all(|value| value.is_finite()));
            assert!(vector.iter().all(|value| value.abs() <= 1.0));
        }
    }

    #[test]
    fn embedder_reports_no_model_work_and_every_passage_fits() {
        let mut embedder = ControlledEmbedder::new();
        assert!(embedder.fits_passage("any length").unwrap());
        assert_eq!(embedder.model_initializations(), 0);
        assert_eq!(embedder.model_initialization_ms(), 0);

        let vectors = embedder
            .embed_passages(&["a".into(), "b".into(), "a".into()])
            .unwrap();
        assert_eq!(vectors.len(), 3);
        assert_eq!(vectors[0], vectors[2]);
        assert_ne!(vectors[0], vectors[1]);
        assert_eq!(
            embedder.embed_query("a").unwrap(),
            vectors[0],
            "queries hash the effective input like passages"
        );
    }

    fn source(id: &str, text: &str) -> DatasetSource {
        DatasetSource {
            source: Source {
                id: id.to_string(),
                text: text.to_string(),
            },
            revision: source_revision(text),
        }
    }

    fn plan(operations: Value) -> MutationPlan {
        serde_json::from_value(json!({ "operations": operations })).unwrap()
    }

    #[test]
    fn mutations_apply_in_memory_like_the_filesystem_script() {
        let mut sources = BTreeMap::from([
            ("a.md".to_string(), source("a.md", "# A\n\nfirst\n")),
            ("b.md".to_string(), source("b.md", "# B\n\nsecond\n")),
            ("c.md".to_string(), source("c.md", "# C\n\nthird\n")),
        ]);
        let summary = apply_mutations(
            &mut sources,
            &plan(json!([
                {"op": "append", "path": "a.md", "text": "## Dodatek\n\nmore\n"},
                {"op": "move", "from": "b.md", "to": "moved-001/b-presunuto.md"},
                {"op": "delete", "path": "c.md"},
                {"op": "add", "path": "added-001.md", "text": "# D\n\nfourth\n"}
            ])),
        )
        .unwrap();
        assert_eq!(
            summary,
            MutationSummary {
                appended: 1,
                moved: 1,
                deleted: 1,
                added: 1,
            }
        );
        assert_eq!(sources.len(), 3);
        assert_eq!(
            sources["a.md"].source.text,
            "# A\n\nfirst\n## Dodatek\n\nmore\n"
        );
        assert_eq!(
            sources["a.md"].revision,
            source_revision("# A\n\nfirst\n## Dodatek\n\nmore\n")
        );
        assert!(!sources.contains_key("b.md"));
        let moved = &sources["moved-001/b-presunuto.md"];
        assert_eq!(moved.source.id, "moved-001/b-presunuto.md");
        assert_eq!(moved.source.text, "# B\n\nsecond\n");
        // A path-only move keeps the content revision, so embeddings stay reusable.
        assert_eq!(moved.revision, source_revision("# B\n\nsecond\n"));
        assert!(!sources.contains_key("c.md"));
        assert_eq!(sources["added-001.md"].source.text, "# D\n\nfourth\n");
    }

    #[test]
    fn mutations_fail_loudly_on_unknown_sources() {
        let mut sources = BTreeMap::from([("a.md".to_string(), source("a.md", "one\n"))]);
        let error = apply_mutations(
            &mut sources,
            &plan(json!([{"op": "append", "path": "missing.md", "text": "x"}])),
        )
        .unwrap_err();
        assert!(error.to_string().contains("missing.md"), "{error}");

        let error = apply_mutations(
            &mut sources,
            &plan(json!([{"op": "delete", "path": "missing.md"}])),
        )
        .unwrap_err();
        assert!(error.to_string().contains("missing.md"), "{error}");
    }

    #[test]
    fn load_mutation_plan_treats_missing_file_as_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_mutation_plan(dir.path()).unwrap().is_none());

        fs::write(
            dir.path().join("mutations.json"),
            r#"{"operations": [{"op": "delete", "path": "a.md"}]}"#,
        )
        .unwrap();
        let loaded = load_mutation_plan(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.operations.len(), 1);

        fs::write(dir.path().join("mutations.json"), "{} definitely not json").unwrap();
        assert!(load_mutation_plan(dir.path()).is_err());
    }
}
