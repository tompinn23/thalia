/**
 * Applies diffs with the client's own renderer, for `tests/differential.rs`.
 *
 * Each input line is a JSON array: a full render followed by diffs. Each output line is
 * a JSON string with the HTML the client ends up with.
 */
import { buildSync } from "esbuild";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

type Tree = { [key: string]: unknown };

interface ClientRenderer {
  mergeDiff(diff: Tree): void;
  toString(): { buffer: string };
  get(): Tree;
}

const entry = fileURLToPath(
  new URL(
    "node_modules/phoenix_live_view/assets/js/phoenix_live_view/rendered.js",
    import.meta.url,
  ),
);
const [bundle] = buildSync({
  entryPoints: [entry],
  bundle: true,
  format: "esm",
  write: false,
}).outputFiles;
// The client checks `window` for `structuredClone`.
Object.assign(globalThis, { window: globalThis });
const { default: Renderer } = (await import(
  `data:text/javascript,${encodeURIComponent(bundle.text)}`
)) as { default: new (viewId: string, rendered: Tree) => ClientRenderer };

/** Removes the marks that make the client skip elements it has already rendered. */
function withoutRenderMarks(tree: Tree): Tree {
  return Object.fromEntries(
    Object.entries(tree)
      .filter(([key]) => key !== "magicId" && key !== "newRender")
      .map(([key, value]) => [
        key,
        typeof value === "object" && value !== null && !Array.isArray(value)
          ? withoutRenderMarks(value as Tree)
          : value,
      ]),
  );
}

function apply([full, ...diffs]: Tree[]): string {
  const renderer = new Renderer("phx-test", full);
  // As in the browser, every merge is followed by a render.
  renderer.toString();
  for (const diff of diffs) {
    renderer.mergeDiff(diff);
    renderer.toString();
  }
  const merged = new Renderer("phx-test", withoutRenderMarks(renderer.get()));
  return merged.toString().buffer.replaceAll(/ data-phx-id="[^"]*"/g, "");
}

for await (const line of createInterface({ input: process.stdin })) {
  console.log(JSON.stringify(apply(JSON.parse(line) as Tree[])));
}
