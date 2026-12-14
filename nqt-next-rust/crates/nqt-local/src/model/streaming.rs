use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use candle_core::{Device, Tensor};
use safetensors::tensor::{Dtype, Metadata};
use sha2::{Digest, Sha256};

use super::{WEIGHTS, check_digest};

const WEIGHTS_BYTES: usize = 470_641_600;

pub(super) fn load(dir: &Path) -> Result<HashMap<String, Tensor>, String> {
    let path = dir.join(WEIGHTS.0);
    load_file(&path).map_err(|error| format!("cannot load E5 weights {}: {error}", path.display()))
}

fn load_file(path: &Path) -> Result<HashMap<String, Tensor>, Box<dyn std::error::Error>> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != WEIGHTS_BYTES as u64 {
        return Err("incorrect size for pinned safetensors asset".into());
    }

    let mut length_bytes = [0; 8];
    file.read_exact(&mut length_bytes)?;
    let length = usize::try_from(u64::from_le_bytes(length_bytes))?;
    if length > 1024 * 1024 {
        return Err("safetensors header exceeds the pinned model's limit".into());
    }
    let mut header = vec![0; length];
    file.read_exact(&mut header)?;
    let metadata: Metadata = serde_json::from_slice(&header)?;
    if metadata.data_len() != WEIGHTS_BYTES - length - length_bytes.len() {
        return Err("incorrect safetensors data size".into());
    }

    let mut hash = Sha256::new();
    hash.update(length_bytes);
    hash.update(&header);
    let mut tensors = HashMap::new();
    for name in metadata.offset_keys() {
        let info = metadata.info(&name).expect("validated tensor metadata");
        let bytes = info.data_offsets.1 - info.data_offsets.0;
        if name == "embeddings.position_ids" && info.dtype == Dtype::I64 && bytes == 4096 {
            // Candle generates absolute positions; still authenticate the stored buffer.
            let mut positions = [0; 4096];
            file.read_exact(&mut positions)?;
            hash.update(positions);
            continue;
        }
        if info.dtype != Dtype::F32 {
            return Err("expected FP32 safetensors weights".into());
        }
        let mut values = vec![0.0_f32; bytes / 4];
        // Hash the same bytes Candle will use, without a second copy of the weights.
        for chunk in values.chunks_mut(16 * 1024) {
            let bytes = bytemuck::cast_slice_mut(chunk);
            file.read_exact(bytes)?;
            hash.update(bytes);
            #[cfg(target_endian = "big")]
            for value in chunk {
                *value = f32::from_bits(value.to_bits().swap_bytes());
            }
        }
        let tensor = Tensor::from_vec(values, info.shape.as_slice(), &Device::Cpu)?;
        tensors.insert(name, tensor);
    }
    if file.read(&mut [0])? != 0 {
        return Err("unexpected trailing safetensors data".into());
    }
    check_digest(path, hash.finalize(), WEIGHTS.1)?;
    Ok(tensors)
}
