//! Coarse finite-rule provider using the existing native/WASM module ABI.
//!
//! Prepare admits a source; workspace allocates state; execution selectors 1 and
//! 2 produce or independently verify a certificate, 3 and 4 the support form.
//! The certificate formats follow the source's declared semiring, listed in the
//! descriptor. Handles bind the caller's instance nonce. Released slots are
//! never reused within an instance.

use ergodis_contract::rule_contract::{
    decode_certificate, decode_program, decode_support_certificate, MAX_BYTES,
};
use ergodis_modules::{
    BUSY, CAPACITY, DESCRIBE, EXECUTE, INVALID, PREPARE, RELEASE, STALE, UNSUPPORTED, WORKSPACE,
};
use ergodis_rules::{WeightedRulePlan, Workspace};

const WORKSPACE_BIT: u32 = 1 << 31;
const MAX_RESOURCES: usize = 32;

/// The provider descriptor bytes returned by DESCRIBE.
pub const fn descriptor() -> &'static [u8] {
    ergodis_rules::provider_descriptor()
}

struct HeldWorkspace {
    plan: usize,
    data: Workspace,
}
struct Context {
    nonce: u32,
    plans: Vec<Option<WeightedRulePlan>>,
    workspaces: Vec<Option<HeldWorkspace>>,
}

impl Context {
    fn handle(&self, index: usize, workspace: bool) -> u64 {
        (u64::from(self.nonce) << 32)
            | u64::from((index as u32 + 1) | if workspace { WORKSPACE_BIT } else { 0 })
    }

    fn index(&self, handle: u64, workspace: bool) -> Result<usize, u32> {
        let low = handle as u32;
        if handle >> 32 != u64::from(self.nonce) || (low & WORKSPACE_BIT != 0) != workspace {
            return Err(STALE);
        }
        (low & !WORKSPACE_BIT)
            .checked_sub(1)
            .map(|i| i as usize)
            .ok_or(STALE)
    }

    fn call(&mut self, op: u32, handle: u64, input: &[u8], out: &mut [u8]) -> Result<usize, u32> {
        match op {
            DESCRIBE => {
                if handle != 0 || !input.is_empty() {
                    return Err(INVALID);
                }
                put(descriptor(), out)
            }
            PREPARE => {
                if handle != 0 {
                    return Err(STALE);
                }
                if out.len() < 8 || self.plans.len() == MAX_RESOURCES {
                    return Err(CAPACITY);
                }
                let source = decode_program(input).map_err(|_| INVALID)?;
                let plan = WeightedRulePlan::new(source).map_err(|_| INVALID)?;
                let handle = self.handle(self.plans.len(), false);
                self.plans.push(Some(plan));
                put(&handle.to_le_bytes(), out)
            }
            WORKSPACE => {
                if !input.is_empty() {
                    return Err(INVALID);
                }
                if out.len() < 8 || self.workspaces.len() == MAX_RESOURCES {
                    return Err(CAPACITY);
                }
                let plan = self.index(handle, false)?;
                let prepared = self.plans.get(plan).and_then(Option::as_ref).ok_or(STALE)?;
                let data = prepared.workspace();
                let handle = self.handle(self.workspaces.len(), true);
                self.workspaces.push(Some(HeldWorkspace { plan, data }));
                put(&handle.to_le_bytes(), out)
            }
            EXECUTE => {
                let index = self.index(handle, true)?;
                let workspace = self
                    .workspaces
                    .get_mut(index)
                    .and_then(Option::as_mut)
                    .ok_or(STALE)?;
                let plan = self
                    .plans
                    .get(workspace.plan)
                    .and_then(Option::as_ref)
                    .ok_or(STALE)?;
                let selector = u32::from_le_bytes(
                    input
                        .get(..4)
                        .ok_or(INVALID)?
                        .try_into()
                        .map_err(|_| INVALID)?,
                );
                match selector {
                    1 => {
                        if input.len() != 4 {
                            return Err(INVALID);
                        }
                        let certificate =
                            plan.certificate(&mut workspace.data).map_err(|_| INVALID)?;
                        put(&serde_json::to_vec(&certificate).map_err(|_| INVALID)?, out)
                    }
                    2 => {
                        let certificate = decode_certificate(&input[4..]).map_err(|_| INVALID)?;
                        plan.verify(&certificate).map_err(|_| INVALID)?;
                        put(br#"{"verified":true}"#, out)
                    }
                    3 => {
                        if input.len() != 4 {
                            return Err(INVALID);
                        }
                        let certificate = plan
                            .support_certificate(&workspace.data)
                            .map_err(|_| INVALID)?;
                        put(&serde_json::to_vec(&certificate).map_err(|_| INVALID)?, out)
                    }
                    4 => {
                        let certificate =
                            decode_support_certificate(&input[4..]).map_err(|_| INVALID)?;
                        plan.verify_support(&certificate).map_err(|_| INVALID)?;
                        put(br#"{"verified":true}"#, out)
                    }
                    _ => Err(UNSUPPORTED),
                }
            }
            RELEASE => {
                if !input.is_empty() {
                    return Err(INVALID);
                }
                if handle as u32 & WORKSPACE_BIT != 0 {
                    let index = self.index(handle, true)?;
                    self.workspaces
                        .get_mut(index)
                        .and_then(Option::take)
                        .ok_or(STALE)?;
                } else {
                    let index = self.index(handle, false)?;
                    if self.workspaces.iter().flatten().any(|w| w.plan == index) {
                        return Err(BUSY);
                    }
                    self.plans
                        .get_mut(index)
                        .and_then(Option::take)
                        .ok_or(STALE)?;
                }
                Ok(0)
            }
            _ => Err(UNSUPPORTED),
        }
    }
}

fn put(bytes: &[u8], out: &mut [u8]) -> Result<usize, u32> {
    if bytes.len() > out.len() {
        return Err(CAPACITY);
    }
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(bytes.len())
}

impl ergodis_modules::guest::Module for Context {
    const MAX_INPUT_BYTES: usize = MAX_BYTES + 4;
    const MAX_OUTPUT_BYTES: usize = MAX_BYTES;
    const MAX_ALLOCATION_BYTES: usize = MAX_BYTES + 4;

    fn new(nonce: u32) -> Self {
        Self {
            nonce,
            plans: Vec::new(),
            workspaces: Vec::new(),
        }
    }

    fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32> {
        Context::call(self, operation, handle, input, output)
    }
}

ergodis_modules::export_guest!(Context);
