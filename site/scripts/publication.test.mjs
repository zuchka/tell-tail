import { existsSync, readFileSync } from "node:fs";
import tellTail from "../release.json" with { type: "json" };

const site = new URL("../dist/", import.meta.url);
const build = JSON.parse(readFileSync(new URL("build-info.json", site)));
const installer = (build.preview ? tellTail.previewWebsiteUrl : tellTail.websiteUrl) + "/install.sh";

const guides = [
  "install",
  "agents",
  "mcp",
  "cli",
  "web",
  "privacy",
  "benchmarks",
  "migrating-from-0.7",
];

for (const [path, rawRef] of [["docs/", tellTail.docsRef], ["docs/next/", tellTail.previewRef]]) {
  const preview = path === "docs/next/";
  const expectedRef = rawRef === "HEAD" ? build.source : rawRef;
  for (const asset of ["index.html", "search/search_index.json", "build-info.json", ...guides.map(g => `${g}/index.html`)]) {
    if (!existsSync(new URL(path + asset, site))) throw new Error("Missing Tell-Tail docs asset: " + path + asset);
  }
  const stripTags = html => html.replace(/<[^>]+>/g, "");
  const install = readFileSync(new URL(path + "install/index.html", site), "utf8");
  const installText = stripTags(install);
  if (!install.includes(installer)) throw new Error(`Installation page ${path}install/ points to wrong installer URL`);
  if (!installText.includes("brew install zuchka/tell-tail/tell-tail")) throw new Error(`Missing Homebrew formula in ${path}install/`);

  const benchText = stripTags(readFileSync(new URL(path + "benchmarks/index.html", site), "utf8"));
  if (!benchText.includes("6.62 MiB") || !benchText.includes("24,577 records/s")) {
    throw new Error(`Missing verified 0.10.0 benchmark metrics in ${path}benchmarks/`);
  }

  const info = JSON.parse(readFileSync(new URL(path + "build-info.json", site), "utf8"));
  if (info.source !== expectedRef || info.version !== tellTail.version || info.channel !== (preview ? "preview" : "stable")) {
    throw new Error(`Tell-Tail docs metadata mismatch in ${path}build-info.json`);
  }
}
