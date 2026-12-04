pub struct Supported(());
impl Supported {
    pub fn detect() -> Option<Self> {
        None
    }
}
#[cfg(test)]
mod tests;

pub struct Kernel(());
impl Kernel {
    pub fn scan(&mut self, _: u32, _: u64) -> Option<crate::Scan> {
        None
    }
}
pub fn compile<E>(
    _: Supported,
    _: &crate::Program<'_>,
    _: impl FnMut(u64) -> Result<(), E>,
) -> Result<Option<Kernel>, E> {
    Ok(None)
}
