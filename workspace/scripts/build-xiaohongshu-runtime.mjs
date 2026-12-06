// Build once per engine/host revision. The packaged editor ships the two
// resulting files so exporting games there does not require Node, npm or Rust.
import fs from 'node:fs'
import path from 'node:path'
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const self = fileURLToPath(import.meta.url)
const templates = path.resolve(path.dirname(self), '../crates/dotzuki-cli/templates')
const wasmPath = process.argv[2]
const output = process.argv[3]
if (!wasmPath) throw new Error('Usage: node build-xiaohongshu-runtime.mjs <mobile.wasm> [output-directory]')
const wasm = fs.readFileSync(wasmPath)
const hash = createHash('sha256').update(wasm).update(fs.readFileSync(self))
for (const dir of ['mini-player', 'xiaohongshu']) {
  for (const name of fs.readdirSync(path.join(templates, dir)).sort().filter(f => f.endsWith('.js'))) {
    hash.update(name).update(fs.readFileSync(path.join(templates, dir, name)))
  }
}
const cache = path.join(path.dirname(path.resolve(wasmPath)), 'xiaohongshu-cache')
const runtime = path.join(cache, hash.digest('hex'))
const files = ['player.js', 'memory.bin']
if (!fs.existsSync(runtime)) {
  fs.mkdirSync(cache, { recursive: true })
  const temp = fs.mkdtempSync(path.join(cache, '.build-'))
  const pkg = path.join(temp, 'player')
  fs.mkdirSync(pkg)
  // npx.cmd needs the Windows command processor. Only literal build arguments
  // are passed to it; workspace and user paths are supplied through cwd/files.
  const npmTool = (version, ...args) => execFileSync('npx', ['--yes', '--package=' + version, '--', ...args], {
    cwd: temp, stdio: ['ignore', 2, 2], shell: process.platform === 'win32',
  })
  const binaryen = 'binaryen@125.0.0'
  try {
    fs.writeFileSync(path.join(temp, 'runner.wasm'), wasm)
    npmTool(binaryen, 'wasm-opt', 'runner.wasm', '-Oz', '--enable-mutable-globals',
      '--enable-nontrapping-float-to-int', '--enable-bulk-memory', '--enable-bulk-memory-opt',
      '--enable-sign-ext', '--enable-reference-types', '--llvm-memory-copy-fill-lowering',
      '--llvm-nontrapping-fptoint-lowering', '--signext-lowering', '--strip-debug',
      '--strip-producers', '--strip-target-features', '-o', 'lowered.wasm')
    npmTool(binaryen, 'wasm-opt', 'lowered.wasm', '--separate-data-segments=player/memory.bin',
      '--pass-arg=separate-data-segments-global-base@0', '-o', 'code.wasm')
    npmTool(binaryen, 'wasm2js', 'code.wasm', '-Oz', '--emscripten', '-o', 'engine.js')
    fs.appendFileSync(path.join(temp, 'engine.js'), '\nexport { instantiate };\n')
    const host = path.join(templates, 'xiaohongshu/player.js').split(path.sep).join('/')
    fs.writeFileSync(path.join(temp, 'entry.js'), 'import { instantiate } from "./engine.js";\n' +
      'import player from ' + JSON.stringify(host) + ';\nplayer.start(instantiate);\n')
    npmTool('esbuild@0.25.12', 'esbuild', 'entry.js', '--bundle', '--format=iife',
      '--target=es2017,chrome61', '--legal-comments=none', '--minify', '--outfile=bundle.js')
    fs.writeFileSync(path.join(pkg, 'player.js'), '/* Dotzuki Mini Tool player v1 */\n' +
      fs.readFileSync(path.join(temp, 'bundle.js'), 'utf8'))
    try { fs.renameSync(pkg, runtime) }
    catch (error) {
      // Another export may have finished the identical build first.
      if (!files.every(name => fs.existsSync(path.join(runtime, name)))) throw error
    }
  } finally { fs.rmSync(temp, { recursive: true, force: true }) }
}
if (output) {
  fs.mkdirSync(output, { recursive: true })
  for (const name of files) fs.copyFileSync(path.join(runtime, name), path.join(output, name))
}
console.log(output ? path.resolve(output) : runtime)
