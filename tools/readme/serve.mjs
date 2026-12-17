// Run a recording against the built browser examples on a private loopback port.
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";

const wasm = new URL("../../crates/neuma-wasm/", import.meta.url);
const files = new Map([
  ["/examples/editor.html", "text/html"],
  ["/examples/psalm.html", "text/html"],
  ["/dist/neuma.mjs", "text/javascript"],
]);

function serve(req, res) {
  const type = files.get(req.url);
  if (!type) return res.writeHead(404).end();
  try {
    const body = readFileSync(new URL(req.url.slice(1), wasm));
    res.writeHead(200, { "Content-Type": type }).end(body);
  } catch (error) {
    console.error(error);
    res.writeHead(500).end();
  }
}

async function routeFonts(page, dir) {
  await page.route("https://fonts.googleapis.com/**", (route) =>
    route.fulfill({ contentType: "text/css", body: readFileSync(join(dir, "css.css")) }));
  await page.route("https://fonts.gstatic.com/**", (route) => {
    const name = new URL(route.request().url()).pathname.slice(1).replaceAll("/", "_");
    return route.fulfill({ contentType: "font/woff2", body: readFileSync(join(dir, name)) });
  });
}

export async function withExample(name, options, record) {
  const { chromium } = await import(process.env.PLAYWRIGHT ?? "playwright");
  const fonts = process.env.FONTS_DIR;
  const server = createServer(serve);
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  let browser;
  try {
    // Keep even the examples' preconnect hints offline when using local fonts.
    browser = await chromium.launch(fonts ? { args: ["--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"] } : {});
    const page = await browser.newPage(options);
    if (fonts) await routeFonts(page, fonts);
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    const response = await page.goto(`http://127.0.0.1:${server.address().port}/examples/${name}.html`);
    if (!response?.ok()) throw new Error(`Cannot load ${name}: ${response?.status() ?? "no response"}`);
    await record(page);
    if (errors.length) throw new Error(errors.join("\n"));
  } finally {
    try {
      await browser?.close();
    } finally {
      server.closeAllConnections?.();
      server.close();
    }
  }
}
