// ───────────────────────────────────────────────────────────────────────────
// sceneLint — deterministic lint for a `.scene` buffer. Catches the high-signal,
// always-computable issues: flags read but never set anywhere (typos / dangling),
// flags set but never read (orphans), and — when the project configures API
// typings (story `ai.apiTypes`) — game.* calls that aren't in the engine API
// (the hallucinated-API bug). No AI. Pure, fast, unit-testable.
// ───────────────────────────────────────────────────────────────────────────
import type { ProjectContext } from './context/projectContext'

export interface LintFinding {
  line: number
  col?: number
  severity: 'warn' | 'info'
  message: string
  flag?: string
}

export interface SceneLintContext {
  usage: { get: Set<string>; set: Set<string> }
  knownGameApis: Set<string> | null
}

export function createSceneLintContext(project: ProjectContext): SceneLintContext {
  const usage = project.scanFlagUsage()
  const api = project.getApiTypes()
  let knownGameApis: Set<string> | null = null
  if (api) {
    const known = new Set([...api.matchAll(/\bgame\.(\w+)/g)].map(x => x[1]))
    if (known.size > 0) knownGameApis = known
  }
  return { usage, knownGameApis }
}

export function lintScene(
  project: ProjectContext,
  content: string,
  precomputed?: SceneLintContext,
): LintFinding[] {
  const ctx = precomputed ?? createSceneLintContext(project)
  const { usage, knownGameApis } = ctx
  const findings: LintFinding[] = []
  const lines = content.split('\n')

  lines.forEach((line, i) => {
    const ln = i + 1
    let m: RegExpExecArray | null

    const reGet = /getFlag\s*\(\s*["']([A-Za-z_][A-Za-z0-9_]*)["']/g
    while ((m = reGet.exec(line)) !== null) {
      if (!usage.set.has(m[1])) findings.push({ line: ln, severity: 'warn', message: `Flag "${m[1]}" is read but never set anywhere.`, flag: m[1] })
    }
    const reSet = /setFlag\s*\(\s*["']([A-Za-z_][A-Za-z0-9_]*)["']/g
    while ((m = reSet.exec(line)) !== null) {
      if (!usage.get.has(m[1])) findings.push({ line: ln, severity: 'info', message: `Flag "${m[1]}" is set but never read anywhere.`, flag: m[1] })
    }
  })

  // game.* API check — only when the project ships API typings to validate against.
  if (knownGameApis) {
    lines.forEach((line, i) => {
      let m: RegExpExecArray | null
      const re = /\bgame\.(\w+)\s*\(/g
      while ((m = re.exec(line)) !== null) {
        if (!knownGameApis.has(m[1])) {
          findings.push({
            line: i + 1,
            severity: 'warn',
            message: `game.${m[1]}(...) is not in the game API — possible typo or hallucinated call.`,
          })
        }
      }
    })
  }

  return findings
}
