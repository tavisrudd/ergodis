//! Bounded scalar collections shared by cold dense adapters.
use crate::{Error, JsonWriter, PayloadReader, PayloadWriter, Result};
use std::io::Write;
pub fn count(n: usize, max: usize) -> Result<u32> {
    if n > max {
        return Err(Error::Limit("dense collection"));
    }
    u32::try_from(n).map_err(|_| Error::Overflow)
}
pub fn read32(r: &mut PayloadReader<'_>, n: u32) -> Result<Vec<u32>> {
    r.claim_records(u64::from(n), 4)?;
    (0..n).map(|_| r.u32()).collect()
}
pub fn read64(r: &mut PayloadReader<'_>, n: u32) -> Result<Vec<u64>> {
    r.claim_records(u64::from(n), 8)?;
    (0..n).map(|_| r.u64()).collect()
}
pub fn write32<W: Write + ?Sized>(w: &mut PayloadWriter<'_, W>, values: &[u32]) -> Result<()> {
    for &v in values {
        w.u32(v)?;
    }
    Ok(())
}
pub fn write64<W: Write + ?Sized>(w: &mut PayloadWriter<'_, W>, values: &[u64]) -> Result<()> {
    for &v in values {
        w.u64(v)?;
    }
    Ok(())
}
pub fn json32(j: &mut JsonWriter<'_>, values: &[u32]) -> Result<()> {
    j.begin_array()?;
    for &v in values {
        j.u32(v)?;
    }
    j.end_array()
}
pub fn json64(j: &mut JsonWriter<'_>, values: &[u64]) -> Result<()> {
    j.begin_array()?;
    for &v in values {
        j.u64(v)?;
    }
    j.end_array()
}

#[cfg(test)]
mod tests;
