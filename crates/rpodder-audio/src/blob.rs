//! Storage encoding of fingerprints: raw little-endian `u32`, 4 bytes per item.

/// Encodes a fingerprint as little-endian `u32` values.
pub fn encode_fingerprint(fingerprint: &[u32]) -> Vec<u8> {
    fingerprint
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// Decodes a fingerprint written by [`encode_fingerprint`]. `None` when the length is not a
/// multiple of 4.
pub fn decode_fingerprint(bytes: &[u8]) -> Option<Vec<u32>> {
    let (chunks, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    Some(
        chunks
            .iter()
            .map(|&chunk| u32::from_le_bytes(chunk))
            .collect(),
    )
}
