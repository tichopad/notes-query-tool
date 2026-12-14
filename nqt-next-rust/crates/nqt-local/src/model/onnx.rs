use std::sync::OnceLock;

use candle_core::{Device, Tensor};
use ort::environment::Environment;
use ort::session::{Session, builder::SessionBuilder};
use ort::value::Tensor as OrtTensor;

use super::{DIMENSIONS, Inputs, pool_hidden};

#[cfg(all(feature = "onnx-gpu", target_os = "linux"))]
mod vulkan;

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

pub(super) struct OnnxModel {
    session: Session,
    gpu: bool,
}

impl OnnxModel {
    pub(super) fn load(bytes: &[u8], workers: usize, prefer_gpu: bool) -> Result<Self, String> {
        // ORT allows one environment for the lifetime of the process.
        let environment = ENVIRONMENT
            .get_or_init(|| ort::init().build().map_err(|error| error.to_string()))
            .as_ref()
            .map_err(|error| format!("cannot initialize E5 ONNX Runtime: {error}"))?;
        #[cfg(feature = "onnx-gpu")]
        if prefer_gpu && gpu_available() {
            let gpu = session_builder(environment, workers).and_then(|builder| {
                let provider = ort::ep::WebGPU::default().build().error_on_failure();
                builder
                    .with_execution_providers([provider])?
                    .commit_from_memory(bytes)
            });
            if let Ok(session) = gpu {
                return Ok(Self { session, gpu: true });
            }
        }
        #[cfg(not(feature = "onnx-gpu"))]
        let _ = prefer_gpu;
        let session = session_builder(environment, workers)
            .and_then(|mut builder| builder.commit_from_memory(bytes))
            .map_err(|error| format!("cannot load E5 ONNX Runtime CPU session: {error}"))?;
        Ok(Self {
            session,
            gpu: false,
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
        let error = |error| format!("E5 ONNX inference failed: {error}");
        let outputs = self
            .session
            .run(ort::inputs! {
                "input_ids" => tensor(&inputs.ids).map_err(error)?,
                "attention_mask" => tensor(&inputs.mask).map_err(error)?,
                "token_type_ids" => tensor(&inputs.types).map_err(error)?,
            })
            .map_err(error)?;
        let (shape, values) = outputs
            .get("last_hidden_state")
            .ok_or("E5 ONNX output is missing last_hidden_state")?
            .try_extract_tensor::<f32>()
            .map_err(error)?;
        let (batch, length) = inputs.shape;
        if **shape != [batch as i64, length as i64, DIMENSIONS as i64] {
            return Err(format!("unexpected E5 ONNX output dimensions: {shape:?}"));
        }
        (|| {
            let hidden = Tensor::from_slice(values, (batch, length, DIMENSIONS), &Device::Cpu)?;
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
