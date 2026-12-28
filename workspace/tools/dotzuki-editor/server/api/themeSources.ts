import fs from 'fs'
import path from 'path'
import { extractThemeNames } from '../../src/lib/systemGuiCatalog'
import { queryProjectViaWasm } from '../rulesEngine'
import type { ProjectConfig } from './projectConfig'

const SKIP_DIRS = new Set(['node_modules', '.git', 'target', 'dist', 'build', 'out'])

function collectGuiRoot(cfg: ProjectConfig): string {
  const uiAct = cfg.activities?.find(a => a.type === 'ui' && a.enabled !== false)
    ?? cfg.activities?.find(a => a.type === 'ui')
  const titleAct = cfg.activities?.find(a => (a.type as string) === 'title-screen' && a.enabled !== false)
    ?? cfg.activities?.find(a => (a.type as string) === 'title-screen')
  const uiCfg = (uiAct?.config ?? {}) as { guiRoot?: string }
  const titleCfg = (titleAct?.config ?? {}) as { guiRoot?: string }
  return (
    (typeof uiCfg.guiRoot === 'string' && uiCfg.guiRoot.length > 0 ? uiCfg.guiRoot : '') ||
    (typeof titleCfg.guiRoot === 'string' && titleCfg.guiRoot.length > 0 ? titleCfg.guiRoot : '') ||
    'assets/ui'
  )
}

/** Collect all project DSL directories matching `manifest.dsl_dirs`:
 *  delegates to Rust `dotzuki_runner::project_query::discover_dsl_dirs` via
 *  WASM when available, with a local JS fallback for clean checkouts without `pkg-node`. */
export function collectDslDirs(projectRoot: string, cfg: ProjectConfig): string[] {
  if (fs.existsSync(path.join(projectRoot, '.dotzuki-editor.json'))) {
    try {
      const res = queryProjectViaWasm(projectRoot, 'discover_dsl_dirs')
      if (res?.ok && Array.isArray(res.dirs)) {
        const seen = new Set<string>()
        const resolved: string[] = []
        for (const rel of res.dirs as string[]) {
          const abs = path.resolve(projectRoot, rel)
          if (!seen.has(abs)) {
            seen.add(abs)
            resolved.push(abs)
          }
        }
        if (resolved.length > 0) return resolved
      }
    } catch {
      // Fall back to local manifest resolution when pkg-node is not built.
    }
  }
  const dataRoot = path.resolve(projectRoot, cfg.dataRoot || 'data')
  const gameScenes = (cfg.game as { scenesDir?: string } | undefined)?.scenesDir
  const dirs: string[] = []
  const seen = new Set<string>()
  const push = (abs: string) => {
    const norm = path.resolve(abs)
    if (!seen.has(norm)) {
      seen.add(norm)
      dirs.push(norm)
    }
  }
  // Mirror `Manifest::dsl_dirs_rel` strictly: scenesDir first, script only when
  // `scriptsDir` is non-empty, story defaults to `maps`, no `enabled` filter,
  // and `assets/ui` fallback only when no ui/title-screen activity exists.
  push(path.resolve(projectRoot, gameScenes && gameScenes.trim() ? gameScenes : 'assets/scenes'))
  let sawGuiActivity = false
  for (const act of cfg.activities ?? []) {
    const ac = (act.config ?? {}) as Record<string, unknown>
    if (act.type === 'script') {
      if (typeof ac.scriptsDir === 'string' && ac.scriptsDir.length > 0) {
        push(path.resolve(dataRoot, ac.scriptsDir))
      }
    } else if (act.type === 'story') {
      const sub = typeof ac.scenesDir === 'string' && ac.scenesDir.length > 0 ? ac.scenesDir : 'maps'
      push(path.resolve(dataRoot, sub))
    } else if (act.type === 'ui' || (act.type as string) === 'title-screen') {
      const sub = typeof ac.guiRoot === 'string' && ac.guiRoot.length > 0 ? ac.guiRoot : 'assets/ui'
      push(path.resolve(projectRoot, sub))
      sawGuiActivity = true
    }
  }
  if (!sawGuiActivity) {
    push(path.resolve(projectRoot, 'assets/ui'))
  }
  return dirs
}

function inside(base: string, target: string): boolean {
  const rel = path.relative(base, target)
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel)
}

/** Collect all `.theme` and `.scene` sources (and extracted `@theme` names)
 *  across every configured DSL directory so editor dropdowns and preview match
 *  `dotzuki-runner`'s compiled `report.themes` set (including inline `.scene` themes). */
export function collectProjectThemes(
  projectRoot: string,
  cfg: ProjectConfig,
): { names: string[]; sources: string[]; byFile: Record<string, string> } {
  const rootAbs = path.resolve(projectRoot)
  let realRoot = rootAbs
  try {
    realRoot = fs.realpathSync(rootAbs)
  } catch {
    return { names: [], sources: [], byFile: {} }
  }
  const seenFiles = new Set<string>()
  const byFile: Record<string, string> = {}

  const walk = (dir: string) => {
    let entries: fs.Dirent[]
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))
    } catch {
      return
    }
    for (const entry of entries) {
      if (entry.name.startsWith('.')) continue
      const full = path.join(dir, entry.name)
      if (entry.isDirectory()) {
        if (SKIP_DIRS.has(entry.name)) continue
        walk(full)
        continue
      }
      if (!entry.isFile() && !entry.isSymbolicLink()) continue
      if (!entry.name.endsWith('.theme') && !entry.name.endsWith('.scene')) continue
      try {
        const real = fs.realpathSync(full)
        if (!inside(realRoot, real)) continue
        const rel = path.relative(realRoot, real).split(path.sep).join('/')
        if (seenFiles.has(rel)) continue
        seenFiles.add(rel)
        const text = fs.readFileSync(real, 'utf-8')
        // Keep all `.theme` files and only `.scene` files that declare `@theme`.
        if (entry.name.endsWith('.theme') || text.includes('@theme')) {
          byFile[rel] = text
        }
      } catch {
        // skip unreadable file
      }
    }
  }

  for (const dir of collectDslDirs(rootAbs, cfg)) {
    try {
      const realDir = fs.realpathSync(dir)
      if (inside(realRoot, realDir) && fs.statSync(realDir).isDirectory()) {
        walk(realDir)
      }
    } catch {
      // ignore missing/escaping DSL dirs
    }
  }

  const orderedKeys = Object.keys(byFile).sort((a, b) => a.localeCompare(b))
  const sources = orderedKeys.map(k => byFile[k]!)
  const names = extractThemeNames(sources)
  return { names, sources, byFile }
}
