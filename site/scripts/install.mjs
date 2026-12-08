import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import release from "../release.json" with { type: "json" };

if (!/^\d+\.\d+\.\d+$/.test(release.version) ||
    release.releaseRef !== "v" + release.version ||
    release.repositoryUrl !== "https://github.com/zuchka/tell-tail")
  throw new Error("Expected a matching stable Tell-Tail release and tag");

const root = new URL("../", import.meta.url);
const installer = readFileSync(new URL("install.sh", root), "utf8")
  .replace("{{tellTailVersion}}", release.version)
  .replace("{{tellTailReleaseUrl}}", `${release.repositoryUrl}/releases/download/${release.releaseRef}`);
mkdirSync(new URL("dist/", root), {recursive: true});
writeFileSync(new URL("dist/install.sh", root), installer);
