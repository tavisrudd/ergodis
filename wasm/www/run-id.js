// Host-issued UUIDv7: 48-bit millisecond timestamp and 74 random bits.
// Identity is distinct from content hashes; clock order is not ownership.
export function newRunId() {
  const time = Date.now();
  if (!Number.isSafeInteger(time) || time < 0 || time >= 2 ** 48) throw new Error("Clock is outside the UUIDv7 range");
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  const view = new DataView(bytes.buffer);
  view.setUint16(0, Math.floor(time / 2 ** 32));
  view.setUint32(2, time % 2 ** 32);
  bytes[6] = (bytes[6] & 15) | 0x70;
  bytes[8] = (bytes[8] & 63) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
