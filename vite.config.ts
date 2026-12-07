import type { IncomingMessage } from "node:http";
import { lookup } from "node:dns/promises";

import { defineConfig, type Plugin } from "vite";
import wasm from "vite-plugin-wasm";
import topLevelAwait from "vite-plugin-top-level-await";

const NET_LIMIT = 8 * 1024 * 1024;
const POST_LIMIT = 64 * 1024;

// A picture that is not in the APK is fetched by the page. The browser will not
// let that frame read another site's bytes, so the dev server fetches them.
function nekoNet(): Plugin {
  return {
    name: "neko-net",
    configureServer(server) {
      server.middlewares.use(async (req, res, next) => {
        const raw = req.url ?? "";
        if (!raw.startsWith("/__neko_net?")) {
          next();
          return;
        }
        res.setHeader("X-Neko-Net", "1");
        res.setHeader("Cache-Control", "private, max-age=60");
        const method = req.method ?? "GET";
        if (method !== "GET" && method !== "HEAD" && method !== "POST") {
          res.statusCode = 405;
          res.end();
          return;
        }
        const target = new URL(raw, "http://127.0.0.1").searchParams.get("u");
        try {
          const cookie = safeCookie(req.headers["x-neko-cookie"]);
          const body = method === "POST" ? await readBody(req, POST_LIMIT) : null;
          const sentType = String(req.headers["content-type"] ?? "");
          const contentType = sentType.startsWith("application/x-www-form-urlencoded")
            ? "application/x-www-form-urlencoded"
            : "application/json";
          const pulled = await pullPublic(target ?? "", method === "POST" ? "POST" : "GET", body, cookie, contentType);
          res.statusCode = pulled.status;
          res.setHeader("Content-Type", pulled.type);
          if (pulled.cookie) res.setHeader("x-neko-set-cookie", pulled.cookie);
          if (method === "HEAD") res.end();
          else res.end(pulled.body);
        } catch {
          res.statusCode = 400;
          res.end();
        }
      });
    },
  };
}

function safeCookie(raw: string | string[] | undefined): string {
  const value = Array.isArray(raw) ? raw[0] : raw;
  if (!value) return "";
  const clean = value.replace(/[\r\n]/g, "").slice(0, 4096);
  if (!/^[\x20-\x7e]*$/.test(clean)) return "";
  return clean;
}

function readBody(req: IncomingMessage, limit: number): Promise<Buffer> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    let size = 0;
    req.on("data", (chunk: Buffer) => {
      size += chunk.length;
      if (size > limit) {
        reject(new Error("large"));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => resolve(Buffer.concat(chunks)));
    req.on("error", reject);
  });
}

function blockedAddress(address: string): boolean {
  let host = address.toLowerCase().replace(/^\[|\]$/g, "");
  if (host.startsWith("::ffff:")) host = host.slice("::ffff:".length);
  if (host === "::1" || host === "::" || host === "0.0.0.0") return true;
  const v4 = host.match(/^(\d+)\.(\d+)\.(\d+)\.(\d+)$/);
  if (v4) {
    const n = v4.slice(1).map((part) => Number(part));
    if (n.some((part) => part > 255)) return true;
    const [a, b] = n;
    if (a === 0 || a === 10 || a === 127) return true;
    if (a === 169 && b === 254) return true;
    if (a === 172 && b >= 16 && b <= 31) return true;
    if (a === 192 && b === 168) return true;
    if (a === 100 && b >= 64 && b <= 127) return true;
    return false;
  }
  if (host.includes(":")) {
    return host.startsWith("fe80:") || host.startsWith("fc") || host.startsWith("fd");
  }
  return false;
}

async function publicUrl(raw: string): Promise<URL | null> {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return null;
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;
  if (url.username || url.password) return null;
  const host = url.hostname.toLowerCase().replace(/^\[|\]$/g, "");
  if (
    !host ||
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host === "metadata.google.internal"
  ) {
    return null;
  }
  if (blockedAddress(host)) return null;
  let records: { address: string }[];
  try {
    records = await lookup(host, { all: true, verbatim: true });
  } catch {
    return null;
  }
  if (records.length === 0 || records.some((record) => blockedAddress(record.address))) return null;
  return url;
}

async function pullPublic(
  start: string,
  method: "GET" | "POST",
  body: Buffer | null,
  cookie: string,
  contentType: string,
): Promise<{ status: number; type: string; body: Buffer; cookie: string }> {
  let current = await publicUrl(start);
  if (!current) throw new Error("blocked");
  for (let hop = 0; hop < 4; hop++) {
    const headers: Record<string, string> = { Accept: "*/*", "User-Agent": "nekodroid" };
    if (cookie) headers.Cookie = cookie;
    if (method === "POST") headers["Content-Type"] = contentType;
    const response = await fetch(current, {
      method,
      redirect: "manual",
      signal: AbortSignal.timeout(15000),
      headers,
      body: method === "POST" ? (body ?? Buffer.alloc(0)) : undefined,
    });
    if (response.status >= 300 && response.status < 400) {
      const loc = response.headers.get("location");
      if (!loc) throw new Error("redirect");
      const next = await publicUrl(new URL(loc, current).href);
      if (!next) throw new Error("blocked redirect");
      current = next;
      continue;
    }
    const type = (response.headers.get("content-type") ?? "application/octet-stream").split(";")[0].trim();
    const claimed = Number(response.headers.get("content-length") ?? "0");
    if (claimed > NET_LIMIT) throw new Error("large");
    const bytes = Buffer.from(await response.arrayBuffer());
    if (bytes.length > NET_LIMIT) throw new Error("large");
    const setCookie = typeof response.headers.getSetCookie === "function" ? response.headers.getSetCookie() : [];
    const cookieOut = setCookie
      .map((line) => line.split(";")[0]?.trim() ?? "")
      .filter((line) => line.length > 0 && !/[\r\n]/.test(line))
      .join("; ")
      .slice(0, 4096);
    return { status: response.status, type, body: bytes, cookie: cookieOut };
  }
  throw new Error("redirects");
}

export default defineConfig({
  plugins: [wasm(), topLevelAwait(), nekoNet()],
  build: {
    target: "esnext",
  },
});
