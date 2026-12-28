// 브라우저용 node:crypto 대체 구현. office-crypto가 쓰는 것만 만든다.
// - 해시·HMAC: @noble/hashes (순수 JS, 동기)
// - AES-CBC/ECB: aes-js (순수 JS, 동기, 패딩 없음)
// vite.config.js의 resolve.alias가 bare import "crypto"를 이 파일로 연결한다.

import aesjs from 'aes-js'
import { hmac } from '@noble/hashes/hmac.js'
import { md5, sha1 } from '@noble/hashes/legacy.js'
import { sha256, sha384, sha512 } from '@noble/hashes/sha2.js'

const HASHES = { sha1, sha256, sha384, sha512, md5 }
const encoder = new TextEncoder()

function toBytes(data) {
  if (typeof data === 'string') return encoder.encode(data)
  return data instanceof Uint8Array ? data : Uint8Array.from(data)
}

export function createHash(algorithm) {
  const ctor = HASHES[algorithm]
  if (!ctor) throw new Error(`Unsupported hash: ${algorithm}`)
  const h = ctor.create()
  return {
    update(data) {
      h.update(toBytes(data))
      return this
    },
    digest() {
      return h.digest()
    },
  }
}

export function createHmac(algorithm, key) {
  const ctor = HASHES[algorithm]
  if (!ctor) throw new Error(`Unsupported hmac: ${algorithm}`)
  const h = hmac.create(ctor, toBytes(key))
  return {
    update(data) {
      h.update(toBytes(data))
      return this
    },
    digest() {
      return h.digest()
    },
  }
}

function parseAesCipher(cipher) {
  const m = /^(?:aes-(\d+)-(cbc|ecb))$/.exec(cipher)
  if (!m) throw new Error(`Unsupported cipher: ${cipher}`)
  return { bits: Number(m[1]), mode: m[2] }
}

function aesMode(bits, mode, key, iv) {
  const k = Array.from(toBytes(key))
  if (k.length * 8 !== bits) throw new Error(`Bad AES key length: ${k.length}`)
  if (mode === 'cbc') return new aesjs.ModeOfOperation.cbc(k, Array.from(toBytes(iv)))
  return new aesjs.ModeOfOperation.ecb(k)
}

function cipherBox(decrypt, cipher, key, iv) {
  const chunks = []
  return {
    // office-crypto는 setAutoPadding(false)으로만 쓰므로 패딩 처리가 없다
    setAutoPadding() {},
    update(data) {
      chunks.push(toBytes(data))
      return new Uint8Array(0)
    },
    final() {
      const total = chunks.reduce((n, c) => n + c.length, 0)
      const all = new Uint8Array(total)
      let off = 0
      for (const c of chunks) {
        all.set(c, off)
        off += c.length
      }
      const { bits, mode } = parseAesCipher(cipher)
      const out = decrypt
        ? aesMode(bits, mode, key, iv).decrypt(Array.from(all))
        : aesMode(bits, mode, key, iv).encrypt(Array.from(all))
      return Uint8Array.from(out)
    },
  }
}

export function createDecipheriv(cipher, key, iv) {
  return cipherBox(true, cipher, key, iv)
}

export function createCipheriv(cipher, key, iv) {
  return cipherBox(false, cipher, key, iv)
}

// office-crypto의 RSA·난수 경로는 브라우저에서 쓰지 않는다. 호출되면 터진다.
export function createPrivateKey() {
  throw new Error('RSA key API is not available in the browser')
}

export function privateDecrypt() {
  throw new Error('RSA decrypt is not available in the browser')
}

export const constants = {}
