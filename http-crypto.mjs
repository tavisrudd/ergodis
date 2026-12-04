// Local HTTP demo compatibility. Does not make HTTP a secure transport.
// Keep native Web Crypto untouched on HTTPS and localhost.
import {sha256} from './vendor/noble-hashes/sha2.js';
if (!globalThis.crypto.subtle) {
  Object.defineProperty(globalThis.crypto, 'subtle', {value: Object.freeze({
    async digest(algorithm, data) {
      if (String(typeof algorithm === 'string' ? algorithm : algorithm?.name).toUpperCase() !== 'SHA-256')
        throw new DOMException('Only SHA-256 is supported by the HTTP demo adapter', 'NotSupportedError');
      const bytes = ArrayBuffer.isView(data)
        ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
        : new Uint8Array(data);
      return sha256(bytes).buffer;
    },
  })});
}
if (!globalThis.crypto.randomUUID) {
  Object.defineProperty(globalThis.crypto, 'randomUUID', {value: () => {
    const b = crypto.getRandomValues(new Uint8Array(16));
    b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128;
    const hex = Array.from(b, v => v.toString(16).padStart(2, '0')).join('');
    return `${hex.slice(0,8)}-${hex.slice(8,12)}-${hex.slice(12,16)}-${hex.slice(16,20)}-${hex.slice(20)}`;
  }});
}
