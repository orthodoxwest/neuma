// Record the psalm example. See README.md for the browser build and offline font setup.

import { fileURLToPath } from "node:url";
import { withExample } from "./serve.mjs";

const out = process.argv[2] ?? fileURLToPath(new URL("../../docs/images/pointed-psalm.png", import.meta.url));
const options = { viewport: { width: 1100, height: 900 }, deviceScaleFactor: 2, colorScheme: "light" };

await withExample("psalm", options, async (page) => {
  await page.waitForFunction(() => window.neumaPsalm);
  // The image shows the psalter's style alone, without the underlines for checking.
  await page.addStyleTag({ content: ".unsure { text-decoration: none; }" });
  await page.evaluate(() => document.fonts.ready.then(() => window.neumaPsalm.draw()));
  await page.locator("#psalm").screenshot({ path: out });
});

console.log(out);
