/// The model boundary for token budgeting and semantic retrieval.
pub trait Embedder {
    /// Tests the full passage budget, including the model's prefix and special tokens.
    fn fits_passage(&mut self, input: &str) -> Result<bool, String>;

    fn embed_passages(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String>;

    fn embed_query(&mut self, input: &str) -> Result<Vec<f32>, String>;

    /// Cumulative model initializations for this instance.
    fn model_initializations(&self) -> u64 {
        0
    }

    fn model_initialization_ms(&self) -> u64 {
        0
    }

    fn inference_device(&self) -> Option<&'static str> {
        None
    }
}
