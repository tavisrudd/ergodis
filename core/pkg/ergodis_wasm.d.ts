/* tslint:disable */
/* eslint-disable */

/**
 * Immutable original-source access supports, independently checked at admission.
 */
export class AccessFamilies {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Return the original required-pair ordinal whose every support is hit.
     */
    missingRequired(mask: number): number;
    constructor(source: Uint8Array | number[], model: Uint8Array | number[], families: Uint8Array | number[], relation: number, required: Uint32Array | number[], candidates: Uint32Array | number[]);
    sourceId(): Uint8Array;
}

/**
 * Prepared source and presized workspace. Construction performs no optimization.
 */
export class AllocationKernel {
    free(): void;
    [Symbol.dispose](): void;
    advanceSurface(max_jobs: number): number;
    /**
     * Timed execution. Surface construction must be included in solve clocks.
     */
    buildSurface(): void;
    /**
     * Required independent families, additive unit resource costs, no capacities.
     */
    independentMinimumJson(): string;
    constructor(input: string);
    /**
     * Version, scheduled count, choice count, reserved zero, transitions u64,
     * workspace bytes u64, then original-family choices (MAX means skipped).
     * Uint32Array elements cross the boundary without JSON or integer rounding.
     */
    queryDense(capacities: Uint32Array | number[]): Uint32Array;
    /**
     * Exact maximum cardinality and source-local option IDs; MAX means skipped.
     */
    queryJson(capacities: Uint32Array | number[]): string;
    /**
     * Scalar boundary without a wasm-bindgen Result tuple. False means wrong plan.
     */
    resetSurface(): boolean;
    /**
     * Source/workspace limits keep this exact below 2^53; avoid JS BigInt allocation.
     */
    surfaceTransitions(): number;
}

/**
 * Tab-bound, in-process portable runtime session. Its caller supplies a
 * unique host session generation; persistence and transport remain outside
 * this WASM binding.
 */
export class CampaignSession {
    free(): void;
    [Symbol.dispose](): void;
    dispatchJson(input: string): string;
    constructor(unique_session_id: string);
}

/**
 * One composition document, prepared before execution and consumed once.
 */
export class CompositionDenseRequest {
    free(): void;
    [Symbol.dispose](): void;
    constructor(document: string);
    resultJson(bytes: Uint8Array | number[]): string;
    solveDense(): Uint8Array;
}

/**
 * Minimum fork-depth readout over a supplied, parent-complete run catalogue.
 */
export class LineageSession {
    free(): void;
    [Symbol.dispose](): void;
    constructor(input: string);
    readoutJson(): string;
    setOriginJson(input: string): string;
}

/**
 * A prepared surface. Construction validates and presizes; the search runs
 * in `advance` steps so a caller can report progress between them.
 */
export class PrecedenceSurfaceKernel {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Expand at most `max_states` finished-task sets; true once built.
     */
    advance(max_states: number): boolean;
    /**
     * Search counters and the presized workspace, as JSON.
     */
    countersJson(): string;
    constructor(input: string);
    /**
     * One schedule under `capacity` and a lower bound, as JSON; `slots` and
     * `lower` are null when no schedule fits. After a finished search the
     * schedule is shortest and `lower` equals `slots`; after a search
     * stopped at the state capacity, or above the search's task limit, the
     * schedule is shortest only when they agree.
     */
    queryJson(capacity: Uint16Array | number[]): string;
    /**
     * Restart the search from no task finished.
     */
    reset(): void;
}

/**
 * Checked finite recursive query. A Worker should own each mutable session.
 */
export class RecursiveSession {
    free(): void;
    [Symbol.dispose](): void;
    constructor(source_json: string, max_updates: number);
    replaceJson(input: string): string;
    snapshotJson(): string;
}

export class RepositoryImage {
    free(): void;
    [Symbol.dispose](): void;
    apply(request: string): string;
    bytes(): Uint8Array;
    static create(id: string): RepositoryImage;
    exportBundle(): Uint8Array;
    constructor(bytes: Uint8Array | number[]);
    publish(bundle: Uint8Array | number[]): void;
    snapshot(): string;
}

/**
 * Record a fresh child state at an explicitly selected included boundary.
 * The parent bundle remains a read-only input and is retained in the output.
 */
export function captureChildRunBundle(parent_bundle: Uint8Array | number[], parent_record: string, metadata: string, payload: Uint8Array | number[]): Uint8Array;

/**
 * Record supplied host data with the shared portable codec; no execution or verification.
 */
export function captureRunBundle(metadata: string, payload: Uint8Array | number[]): Uint8Array;

/**
 * Decide a bounded `QF_UFIDL` refinement verification condition (`assumptions => goal`)
 * and return a `CheckResult` JSON carrying either an independently checkable UNSAT proof
 * or a concrete counterexample model.
 */
export function checkUfidlJson(vc_json: string): string;

/**
 * Accept the same composition document and return the same result schema as native `compose`.
 * Browser input limits are applied before mathematical compilation.
 */
export function composeJson(input: string): string;

/**
 * Fresh producer evaluation; this operation makes no checked-cost claim.
 */
export function evaluateWeightedJson(source: Uint8Array | number[], rows: number, work: number): string;

/**
 * Execute one bounded reduction-language document through the core-owned cold
 * parser, checker, and solver boundary.
 */
export function executeReductionJson(input: string): string;

export function forkBundle(input: Uint8Array | number[], parent: string, run_id: string, spec: string, mode: string): Uint8Array;

/**
 * Inspect bounded offline data without executing or verifying mathematics.
 */
export function inspectBundleJson(input: Uint8Array | number[]): string;

/**
 * Read bounded fact assets with the shared canonical text parser.
 */
export function parseFactColumns(bytes: Uint8Array | number[], arity: number): Uint32Array;

/**
 * Complete support-family producer over an independently checked least model.
 */
export function produceAccessFamilies(source: Uint8Array | number[], model_bytes: Uint8Array | number[]): Uint8Array;

/**
 * Dense ranked proposal boundary: row-major points, one score per row.
 */
export function proposeEvolutionDense(bounds: Uint16Array | number[], points: Uint16Array | number[], scores: Float64Array | number[], beam: number): Uint16Array;

/**
 * Propose bounded parameter mutations using observed scores. No proof admission.
 */
export function proposeEvolutionJson(input: string): string;

/**
 * Retrieve included, integrity-checked bytes; no execution or proof authority.
 */
export function readBundleContent(input: Uint8Array | number[], id: string): Uint8Array;

/**
 * Retrieve 1–32 included blobs after one bundle parse.
 *
 * `ids_json` is limited to 4096 UTF-8 bytes. The packed result is a little-endian
 * u32 count followed by each little-endian u32 byte length and payload in request
 * order; the complete response, including headers, is limited to 16 MiB.
 */
export function readBundleContents(input: Uint8Array | number[], ids_json: string): Uint8Array;

/**
 * Execute an incremental SMT-LIB2 (`QF_UFLIA`) script using the CDCL(T) solver
 * and return newline-separated responses (`sat`, `unsat`, `unknown`, models).
 */
export function runSmtLib(script: string): string;

/**
 * Compile and query the legacy flat-label composition format.
 * Prime orders 2 through 251 and GF(4) (order 4, modulus x²+x+1) are supported.
 * Use `composeJson` for rectangular geometry and a distinct target table.
 *
 * The string boundary keeps JavaScript number and ownership semantics explicit.
 */
export function solveCompositionJson(input: string): string;

export function verifyBundleJson(input: Uint8Array | number[], record: string, evidence: string): string;

/**
 * Independently check a fresh Boolean certificate and its required access.
 */
export function verifyRequiredAccess(source: Uint8Array | number[], model_bytes: Uint8Array | number[], relation: number, required: Uint32Array | number[]): number;

/**
 * Independently verify a `CheckResult` JSON against its `RefinementVc` JSON
 * without invoking the solver.
 */
export function verifyUfidlJson(vc_json: string, result_json: string): string;

/**
 * Re-admit source and independently check complete support and closure.
 */
export function verifyWeightedRoute(source: Uint8Array | number[], result: Uint8Array | number[], envelope: Uint8Array | number[]): Uint32Array;

/**
 * Build canonical route bytes; the caller binds the supplied graph and gates.
 */
export function weightedRouteSource(domain: number, links: Uint8Array | number[], sources: Uint8Array | number[]): Uint8Array;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_accessfamilies_free: (a: number, b: number) => void;
    readonly __wbg_allocationkernel_free: (a: number, b: number) => void;
    readonly __wbg_campaignsession_free: (a: number, b: number) => void;
    readonly __wbg_compositiondenserequest_free: (a: number, b: number) => void;
    readonly __wbg_lineagesession_free: (a: number, b: number) => void;
    readonly __wbg_precedencesurfacekernel_free: (a: number, b: number) => void;
    readonly __wbg_recursivesession_free: (a: number, b: number) => void;
    readonly __wbg_repositoryimage_free: (a: number, b: number) => void;
    readonly accessfamilies_missingRequired: (a: number, b: number) => [number, number, number];
    readonly accessfamilies_new: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => [number, number, number];
    readonly accessfamilies_sourceId: (a: number) => [number, number];
    readonly allocationkernel_advanceSurface: (a: number, b: number) => number;
    readonly allocationkernel_buildSurface: (a: number) => [number, number];
    readonly allocationkernel_independentMinimumJson: (a: number) => [number, number, number, number];
    readonly allocationkernel_new: (a: number, b: number) => [number, number, number];
    readonly allocationkernel_queryDense: (a: number, b: number, c: number) => [number, number, number, number];
    readonly allocationkernel_queryJson: (a: number, b: number, c: number) => [number, number, number, number];
    readonly allocationkernel_resetSurface: (a: number) => number;
    readonly allocationkernel_surfaceTransitions: (a: number) => number;
    readonly campaignsession_dispatchJson: (a: number, b: number, c: number) => [number, number, number, number];
    readonly campaignsession_new: (a: number, b: number) => [number, number, number];
    readonly captureChildRunBundle: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number, number];
    readonly captureRunBundle: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly checkUfidlJson: (a: number, b: number) => [number, number, number, number];
    readonly composeJson: (a: number, b: number) => [number, number, number, number];
    readonly compositiondenserequest_new: (a: number, b: number) => [number, number, number];
    readonly compositiondenserequest_resultJson: (a: number, b: number, c: number) => [number, number, number, number];
    readonly compositiondenserequest_solveDense: (a: number) => [number, number, number, number];
    readonly evaluateWeightedJson: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly executeReductionJson: (a: number, b: number) => [number, number, number, number];
    readonly forkBundle: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number, number];
    readonly inspectBundleJson: (a: number, b: number) => [number, number, number, number];
    readonly lineagesession_new: (a: number, b: number) => [number, number, number];
    readonly lineagesession_readoutJson: (a: number) => [number, number, number, number];
    readonly lineagesession_setOriginJson: (a: number, b: number, c: number) => [number, number, number, number];
    readonly parseFactColumns: (a: number, b: number, c: number) => [number, number, number, number];
    readonly precedencesurfacekernel_advance: (a: number, b: number) => [number, number, number];
    readonly precedencesurfacekernel_countersJson: (a: number) => [number, number];
    readonly precedencesurfacekernel_new: (a: number, b: number) => [number, number, number];
    readonly precedencesurfacekernel_queryJson: (a: number, b: number, c: number) => [number, number, number, number];
    readonly precedencesurfacekernel_reset: (a: number) => void;
    readonly produceAccessFamilies: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly proposeEvolutionDense: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
    readonly proposeEvolutionJson: (a: number, b: number) => [number, number, number, number];
    readonly readBundleContent: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly readBundleContents: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly recursivesession_new: (a: number, b: number, c: number) => [number, number, number];
    readonly recursivesession_replaceJson: (a: number, b: number, c: number) => [number, number, number, number];
    readonly recursivesession_snapshotJson: (a: number) => [number, number, number, number];
    readonly repositoryimage_apply: (a: number, b: number, c: number) => [number, number, number, number];
    readonly repositoryimage_bytes: (a: number) => [number, number];
    readonly repositoryimage_create: (a: number, b: number) => [number, number, number];
    readonly repositoryimage_exportBundle: (a: number) => [number, number, number, number];
    readonly repositoryimage_new: (a: number, b: number) => [number, number, number];
    readonly repositoryimage_publish: (a: number, b: number, c: number) => [number, number];
    readonly repositoryimage_snapshot: (a: number) => [number, number, number, number];
    readonly runSmtLib: (a: number, b: number) => [number, number, number, number];
    readonly solveCompositionJson: (a: number, b: number) => [number, number, number, number];
    readonly verifyBundleJson: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly verifyRequiredAccess: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number];
    readonly verifyUfidlJson: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly verifyWeightedRoute: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly weightedRouteSource: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
