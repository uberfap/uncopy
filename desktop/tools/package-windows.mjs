// Build a native Windows installer and its trusted, same-revision sidecar.
// No downloading an arbitrary worker or searching PATH for Uncopy.
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import {createReadStream} from "node:fs";
import {copyFile,mkdir,readFile,writeFile} from "node:fs/promises";
import {dirname,join,resolve} from "node:path";
import {fileURLToPath} from "node:url";
import assert from "node:assert/strict";

const desktop=resolve(dirname(fileURLToPath(import.meta.url)),"..");
const root=resolve(desktop,"..");
if(process.platform!=="win32") throw Error("Windows packaging requires a Windows build host.");
function run(command,args,cwd,capture=false) {
  const result=spawnSync(command,args,{cwd,encoding:"utf8",stdio:capture?["ignore","pipe","inherit"]:"inherit",windowsHide:true});
  if(result.error) throw result.error;
  if(result.status!==0) throw Error(command+" failed: "+result.status);
  return result.stdout?.trim();
}
function metadata(cwd) {
  return JSON.parse(run("cargo",["metadata","--locked","--no-deps","--format-version","1"],cwd,true));
}
const host=run("rustc",["-vV"],root,true).match(/^host: (.+)$/m)?.[1];
assert.ok(host==="x86_64-pc-windows-msvc"||host==="aarch64-pc-windows-msvc","Unsupported Windows host");
const engine=metadata(root);
const native=metadata(join(desktop,"src-tauri"));
const version=engine.packages.find(p=>p.name==="uncopy")?.version;
assert.ok(version);
assert.equal(native.packages.find(p=>p.name==="uncopy-desktop")?.version,version);
run("cargo",["build","--locked","--release","--target",host,"-p","uncopy"],root);
const worker=join(engine.target_directory,host,"release","uncopy.exe");
assert.equal(run(worker,["--version"],root,true),"uncopy "+version);
const staging=join(desktop,"src-tauri","binaries");
await mkdir(staging,{recursive:true});
const staged=join(staging,"uncopy-"+host+".exe");
await copyFile(worker,staged);
async function digest(path) {
  const hash=createHash("sha256");
  for await(const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest("hex");
}
const workerHash=await digest(worker);
assert.equal(await digest(staged),workerHash);
const cliRoot=join(desktop,"node_modules","@tauri-apps","cli");
const cli=JSON.parse(await readFile(join(cliRoot,"package.json"),"utf8"));
const bin=typeof cli.bin==="string"?cli.bin:cli.bin?.tauri;
assert.ok(bin,"Tauri CLI entry point missing; run npm ci first.");
run(process.execPath,[join(cliRoot,bin),"build","--target",host,"--config",
  join(desktop,"src-tauri","windows-bundle.json"),"--bundles","nsis","--ci"],desktop);
const release=join(native.target_directory,host,"release");
const manifest={schema:1,version,host,commit:run("git",["rev-parse","HEAD"],root,true),
  worker_sha256:workerHash,release_directory:release};
await writeFile(join(staging,"package-manifest.json"),JSON.stringify(manifest,null,2)+"\n");
console.log(JSON.stringify(manifest,null,2));
