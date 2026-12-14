use std::sync::{Arc, OnceLock};

use candle_core::{Device, Tensor};
use ort::environment::Environment;
use ort::session::{Session, builder::SessionBuilder};
use ort::value::Tensor as OrtTensor;

use super::{Inputs, pool_hidden};

#[cfg(all(feature = "onnx-gpu", target_os = "linux"))]
mod vulkan;

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

pub(super) struct OnnxModel {
    session: Session,
    gpu: bool,
    dimensions: usize,
    sentence_output: bool,
}

impl OnnxModel {
    pub(super) fn load(
        bytes: &[u8],
        external: Option<(&str, Vec<u8>)>,
        workers: usize,
        prefer_gpu: bool,
        dimensions: usize,
    ) -> Result<Self, String> {
        // ORT allows one environment for the lifetime of the process.
        let environment = ENVIRONMENT
            .get_or_init(|| ort::init().build().map_err(|error| error.to_string()))
            .as_ref()
            .map_err(|error| format!("cannot initialize ONNX Runtime: {error}"))?;
        #[cfg(feature = "onnx-gpu")]
        if prefer_gpu && gpu_available() {
            let gpu = session_builder(environment, workers).and_then(|builder| {
                let provider = ort::ep::WebGPU::default().build().error_on_failure();
                builder
                    .with_execution_providers([provider])?
                    .commit_from_memory(bytes)
            });
            if let Ok(session) = gpu {
                return Ok(Self {
                    session,
                    gpu: true,
                    dimensions,
                    sentence_output: false,
                });
            }
        }
        #[cfg(not(feature = "onnx-gpu"))]
        let _ = prefer_gpu;
        let sentence_output = external.is_some();
        let session = session_builder(environment, workers)
            .and_then(|builder| {
                let mut builder = match external {
                    Some((name, data)) => {
                        builder.with_external_initializer_file_in_memory(name, Arc::from(data))?
                    }
                    None => builder,
                };
                builder.commit_from_memory(bytes)
            })
            .map_err(|error| format!("cannot load ONNX Runtime CPU session: {error}"))?;
        Ok(Self {
            session,
            gpu: false,
            dimensions,
            sentence_output,
        })
    }

    pub(super) fn uses_gpu(&self) -> bool {
        self.gpu
    }

    pub(super) fn forward(&mut self, inputs: &Inputs) -> Result<Vec<Vec<f32>>, String> {
        let tensor = |data: &[u32]| {
            let values = data.iter().copied().map(i64::from).collect::<Vec<_>>();
            OrtTensor::from_array(([inputs.shape.0, inputs.shape.1], values))
        };
        let error = |error| format!("ONNX inference failed: {error}");
        let mut tensors = ort::inputs! {
            "input_ids" => tensor(&inputs.ids).map_err(error)?,
            "attention_mask" => tensor(&inputs.mask).map_err(error)?,
        };
        if self
            .session
            .inputs()
            .iter()
            .any(|input| input.name() == "token_type_ids")
        {
            tensors.push((
                "token_type_ids".into(),
                tensor(&inputs.types).map_err(error)?.into(),
            ));
        }
        let outputs = self.session.run(tensors).map_err(error)?;
        let output = if self.sentence_output {
            "sentence_embedding"
        } else {
            "last_hidden_state"
        };
        let (shape, values) = outputs
            .get(output)
            .ok_or_else(|| format!("ONNX output is missing {output}"))?
            .try_extract_tensor::<f32>()
            .map_err(error)?;
        let (batch, length) = inputs.shape;
        let dimensions = self.dimensions;
        if self.sentence_output {
            if **shape != [batch as i64, dimensions as i64] {
                return Err(format!(
                    "unexpected ONNX sentence output dimensions: {shape:?}"
                ));
            }
            return Ok(values
                .chunks_exact(dimensions)
                .map(<[f32]>::to_vec)
                .collect());
        }
        if **shape != [batch as i64, length as i64, dimensions as i64] {
            return Err(format!("unexpected E5 ONNX output dimensions: {shape:?}"));
        }
        (|| {
            let hidden = Tensor::from_slice(values, (batch, length, dimensions), &Device::Cpu)?;
            let mask = Tensor::from_slice(&inputs.mask, inputs.shape, &Device::Cpu)?;
            pool_hidden(&hidden, &mask)
        })()
        .map_err(|error: candle_core::Error| format!("E5 ONNX pooling failed: {error}"))
    }
}

#[cfg(all(feature = "onnx-gpu", target_os = "linux"))]
fn gpu_available() -> bool {
    vulkan::hardware_gpu_available()
}

#[cfg(all(feature = "onnx-gpu", not(target_os = "linux")))]
fn gpu_available() -> bool {
    true // Let Dawn probe its native backend.
}

fn session_builder(environment: &Environment, workers: usize) -> ort::Result<SessionBuilder> {
    // The calling thread participates in ORT's intra-op budget. Inter-op
    // parallelism would create a second pool.
    Ok(Session::builder(environment)?
        .with_intra_threads(workers)?
        .with_parallel_execution(false)?
        .with_no_environment_execution_providers()?
        .with_intra_op_spinning(false)?)
}
