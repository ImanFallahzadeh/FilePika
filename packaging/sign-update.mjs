import { createHash, createPrivateKey, createPublicKey, sign, verify } from "node:crypto";
import { createReadStream, lstatSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [, , dir, tag] = process.argv;
if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw Error("Invalid release tag");
const key = createPrivateKey(process.env.FILEPIKA_UPDATE_KEY);
delete process.env.FILEPIKA_UPDATE_KEY;
const pinned = createPublicKey({
  key: readFileSync(new URL("./update-public.der", import.meta.url)),
  format: "der", type: "spki",
});
if (key.asymmetricKeyType !== "ed25519" || !createPublicKey(key).equals(pinned)) {
  throw Error("Update signing key does not match the pinned Ed25519 key");
}

const assets = [];
for (const edition of ["", "-Media"]) {
  for (const [target, ext] of [
    ["Windows-x64", ".exe"], ["Windows-x64", "-Setup.exe"],
    ["Linux-x64", ".tar.gz"], ["macOS-Intel", ".zip"], ["macOS-Apple-Silicon", ".zip"],
  ]) {
    const name = `FilePika-${target}${edition}${ext}`;
    const path = join(dir, name);
    const stat = lstatSync(path);
    if (!stat.isFile() || !Number.isSafeInteger(stat.size) || stat.size <= 0) {
      throw Error(`Invalid package: ${name}`);
    }
    const hash = createHash("sha256");
    for await (const chunk of createReadStream(path)) hash.update(chunk);
    assets.push({ name, size: stat.size, digest: "sha256:" + hash.digest("hex") });
  }
}
const data = Buffer.from(JSON.stringify({ tag_name: tag, draft: false, prerelease: false, assets }, null, 2) + "\n");
const signature = sign(null, data, key);
if (!verify(null, data, pinned, signature)) throw Error("Update signature failed verification");
writeFileSync(join(dir, "FilePika-update.json"), data, { flag: "wx" });
writeFileSync(join(dir, "FilePika-update.json.sig"), signature, { flag: "wx" });
