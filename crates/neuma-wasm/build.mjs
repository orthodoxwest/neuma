// Builds dist/neuma.mjs: the wasm module, optimized and gzipped, inlined into the glue; and
// dist/neuma-external.mjs, the glue alone, which fetches dist/neuma.wasm.
//
//   cargo build -p neuma-wasm --target wasm32-unknown-unknown --profile wasm
//   node crates/neuma-wasm/build.mjs [path/to/wasm-opt]
//
// Without wasm-opt the module is inlined as cargo built it.

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Scan the glue before inserting the payload. Treat comments as whitespace between
// tokens, retaining line breaks for automatic semicolon insertion. Only collapse
// whitespace outside literals (including the raw parts of nested templates).
export function stripComments(source) {
  let i = 0;
  const gap = /(?:\s+|\/\/[^\r\n\u2028\u2029]*|\/\*[\s\S]*?\*\/)+/y;
  const token = /"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|[\p{ID_Continue}$]+|\+\+|--|./uy;
  const regex = /\/(?:\\.|[^/\\[\r\n\u2028\u2029]|\[(?:\\.|[^\]\\\r\n\u2028\u2029])*\])+\/[a-z]*/y;

  function take(pattern) {
    pattern.lastIndex = i;
    const match = pattern.exec(source);
    if (!match) return "";
    i = pattern.lastIndex;
    return match[0];
  }

  function template() {
    let out = "`";
    while (i < source.length) {
      const c = source[i++];
      out += c;
      if (c === "`") return out;
      if (c === "\\") out += source[i++];
      if (c === "$" && source[i] === "{") {
        i++;
        out += "{" + code();
      }
    }
    throw new SyntaxError("Unterminated template literal");
  }

  function code() {
    let out = "", previous = "";
    let canStartRegex = true;
    const parens = [], braces = [];
    while (i < source.length) {
      const space = take(gap);
      if (space) {
        const newline = /[\r\n\u2028\u2029]/.test(space);
        if (newline) out += "\n" + space.match(/[ \t]*$/)[0];
        else out += " ";
        if (i === source.length) break;
      }
      // A slash introducing an expression can start a regexp. After a value
      // it divides, including after a call or a postfix increment.
      const t = (canStartRegex && take(regex)) || take(token);
      if (t === "`") {
        out += template();
        canStartRegex = false;
      } else {
        out += t;
        if (t === "(") {
          parens.push(/^(if|while|for|with|switch|catch)$/.test(previous));
          canStartRegex = true;
        } else if (t === ")") {
          canStartRegex = parens.pop();
        } else if (t === "{") {
          // A statement block can be followed by a regexp. An object is a value.
          braces.push(!previous || /^([);{}]|else|do|try|finally)$/.test(previous));
          canStartRegex = true;
        } else if (t === "}") {
          if (!braces.length) return out; // end of a template substitution
          canStartRegex = braces.pop();
        } else if (/^[\p{ID_Continue}$]/u.test(t)) {
          canStartRegex = previous !== "." &&
            /^(return|throw|case|delete|void|typeof|new|in|of|instanceof|yield|await|else|do|default)$/.test(t);
        } else {
          canStartRegex = !/^(['"\]]|\+\+|--|\/.)/.test(t);
        }
      }
      previous = t;
    }
    return out;
  }

  return code().trim() + "\n";
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const here = dirname(fileURLToPath(import.meta.url));
  const root = join(here, "../..");
  const built = join(root, "target/wasm32-unknown-unknown/wasm/neuma_wasm.wasm");
  const dist = join(here, "dist");
  mkdirSync(dist, { recursive: true });

  let wasmPath = built;
  const wasmOpt = process.argv[2];
  if (wasmOpt) {
    wasmPath = join(dist, "neuma.wasm");
    execFileSync(wasmOpt, [
      "-Oz", "--enable-bulk-memory", "--enable-nontrapping-float-to-int", "--enable-sign-ext",
      "--enable-mutable-globals", built, "-o", wasmPath,
    ]);
  } else if (existsSync(built)) {
    writeFileSync(join(dist, "neuma.wasm"), readFileSync(built));
  }
  const wasm = readFileSync(wasmPath);
  const compressed = gzipSync(wasm, { level: 9 });
  const packed = compressed.toString("base64");
  const source = readFileSync(join(here, "js/neuma.mjs"), "utf8");
  const marker = 'const WASM_GZIP_BASE64 = "";\nconst wasmUrl = () => null;';
  const glue = stripComments(source);
  if (!glue.includes(marker)) throw new Error("marker missing from js/neuma.mjs");
  // One self-contained module, the wasm inlined; and one that fetches neuma.wasm beside it.
  writeFileSync(join(dist, "neuma.mjs"), glue.replace(marker, `const WASM_GZIP_BASE64 = "${packed}";\nconst wasmUrl = () => null;`));
  writeFileSync(
    join(dist, "neuma-external.mjs"),
    glue.replace(marker, 'const WASM_GZIP_BASE64 = "";\nconst wasmUrl = () => new URL("./neuma.wasm", import.meta.url);'),
  );
  const types = readFileSync(join(here, "js/neuma.d.mts"), "utf8");
  writeFileSync(join(dist, "neuma.d.mts"), types);
  writeFileSync(join(dist, "neuma-external.d.mts"), types);
  console.log(`dist/neuma.mjs: ${(packed.length / 1024).toFixed(0)} KB of inlined wasm (${(wasm.length / 1024).toFixed(0)} KB raw, ${(compressed.length / 1024).toFixed(0)} KB gzipped)`);
}
