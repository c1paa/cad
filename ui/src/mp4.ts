// Video files from frames: H.264 from the browser's encoder, packed into an MP4 that QuickTime and everything else
// plays. Frames come at their own pace (a traced frame can take seconds), the file keeps an even frame rate.

const u32 = (n: number) => [(n >>> 24) & 255, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
const u16 = (n: number) => [(n >>> 8) & 255, n & 255];
const str = (s: string) => [...s].map(c => c.charCodeAt(0));
type B = number[] | Uint8Array;
function box(type: string, ...parts: B[]): Uint8Array {
  const n = 8 + parts.reduce((a, p) => a + p.length, 0), o = new Uint8Array(n);
  o.set(u32(n), 0); o.set(str(type), 4);
  let at = 8; for (const p of parts) { o.set(p, at); at += p.length; }
  return o;
}
const full = (type: string, v: number, flags: number, ...parts: B[]) => box(type, [v, (flags >> 16) & 255, (flags >> 8) & 255, flags & 255], ...parts);
const MATRIX = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000].flatMap(u32);

/** Packs encoded H.264 samples (AVC format, with the decoder's avcC) into an MP4 file. */
export function mp4(w: number, h: number, fps: number, avcC: Uint8Array, samples: { data: Uint8Array; key: boolean }[]): Uint8Array {
  const scale = fps * 1000, dur = 1000, n = samples.length, total = n * dur;
  const sizes = samples.map(s => s.data.length), mdatLen = sizes.reduce((a, b) => a + b, 0);
  const ftyp = box("ftyp", str("isom"), u32(512), str("isomiso2avc1mp41"));
  const build = (chunkAt: number) => {
    const avc1 = box("avc1", [0, 0, 0, 0, 0, 0], u16(1), new Array(16).fill(0), u16(w), u16(h), u32(0x480000), u32(0x480000), u32(0), u16(1), new Array(32).fill(0), u16(0x18), u16(0xffff), box("avcC", avcC));
    const stbl = box("stbl",
      full("stsd", 0, 0, u32(1), avc1),
      full("stts", 0, 0, u32(1), u32(n), u32(dur)),
      full("stss", 0, 0, u32(samples.filter(s => s.key).length), samples.flatMap((s, i) => (s.key ? u32(i + 1) : []))),
      full("stsc", 0, 0, u32(1), u32(1), u32(n), u32(1)),
      full("stsz", 0, 0, u32(0), u32(n), sizes.flatMap(u32)),
      full("stco", 0, 0, u32(1), u32(chunkAt)));
    const minf = box("minf", full("vmhd", 0, 1, u16(0), u16(0), u16(0), u16(0)), box("dinf", full("dref", 0, 0, u32(1), full("url ", 0, 1))), stbl);
    const mdia = box("mdia", full("mdhd", 0, 0, u32(0), u32(0), u32(scale), u32(total), u16(0x55c4), u16(0)), full("hdlr", 0, 0, u32(0), str("vide"), u32(0), u32(0), u32(0), str("Tenon video"), [0]), minf);
    const tkhd = full("tkhd", 0, 3, u32(0), u32(0), u32(1), u32(0), u32(total), u32(0), u32(0), u16(0), u16(0), u16(0), u16(0), MATRIX, u32(w << 16), u32(h << 16));
    const mvhd = full("mvhd", 0, 0, u32(0), u32(0), u32(scale), u32(total), u32(0x10000), u16(0x100), u16(0), u32(0), u32(0), MATRIX, new Array(24).fill(0), u32(2));
    return box("moov", mvhd, box("trak", tkhd, mdia));
  };
  // the chunk offset depends on the size of moov, which does not depend on the offset's value
  const moovLen = build(0).length, at = ftyp.length + moovLen + 8;
  const moov = build(at);
  const out = new Uint8Array(at + mdatLen);
  out.set(ftyp, 0); out.set(moov, ftyp.length); out.set(u32(8 + mdatLen), ftyp.length + moovLen); out.set(str("mdat"), ftyp.length + moovLen + 4);
  let p = at; for (const s of samples) { out.set(s.data, p); p += s.data.length; }
  return out;
}

/** Can this browser encode H.264 itself? */
export async function canEncode(w: number, h: number): Promise<boolean> {
  const VE = (globalThis as any).VideoEncoder;
  if (!VE) return false;
  try { return !!(await VE.isConfigSupported(config(w, h, 30))).supported; } catch { return false; }
}
function config(w: number, h: number, fps: number) {
  // High profile; level 5.1 so that 4K fits
  return { codec: "avc1.640033", width: w, height: h, framerate: fps, bitrate: Math.round(w * h * fps * 0.25), avc: { format: "avc" }, latencyMode: "quality" };
}

/** Feeds canvases in one by one, then gives the file. */
export class Recorder {
  private enc: any;
  private samples: { data: Uint8Array; key: boolean }[] = [];
  private avcC: Uint8Array | null = null;
  private err: any = null;
  private n = 0;
  constructor(public w: number, public h: number, public fps = 30) {
    const VE = (globalThis as any).VideoEncoder;
    this.enc = new VE({
      output: (chunk: any, meta: any) => {
        const d = new Uint8Array(chunk.byteLength); chunk.copyTo(d);
        this.samples.push({ data: d, key: chunk.type === "key" });
        const desc = meta?.decoderConfig?.description;
        if (desc && !this.avcC) this.avcC = new Uint8Array(desc instanceof ArrayBuffer ? desc : desc.buffer.slice(desc.byteOffset, desc.byteOffset + desc.byteLength));
      },
      error: (e: any) => (this.err = e),
    });
    this.enc.configure(config(w, h, fps));
  }
  /** Adds the canvas as the next frame. */
  async add(c: HTMLCanvasElement | OffscreenCanvas) {
    if (this.err) throw this.err;
    const VF = (globalThis as any).VideoFrame, us = Math.round((this.n * 1e6) / this.fps);
    const f = new VF(c, { timestamp: us, duration: Math.round(1e6 / this.fps) });
    this.enc.encode(f, { keyFrame: this.n % (this.fps * 2) === 0 });
    f.close(); this.n++;
    // do not let frames pile up in the encoder
    while (this.enc.encodeQueueSize > 4) await new Promise(r => setTimeout(r, 5));
  }
  async done(): Promise<Uint8Array> {
    await this.enc.flush(); this.enc.close();
    if (this.err) throw this.err;
    if (!this.avcC) throw new Error("the encoder gave no decoder description");
    return mp4(this.w, this.h, this.fps, this.avcC, this.samples);
  }
}
