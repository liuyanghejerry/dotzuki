// ───────────────────────────────────────────────────────────────────────────
// applyChange — the single write surface for accepted proposals.
//
// The review tray (client) calls POST /api/ai/apply-change once per accepted
// proposal. The server resolves the target file (per kind) via ProjectContext
// and writes the new content, returning the previous content as `backup` so the
// client can offer Revert (re-apply `before`, or delete a freshly-created file).
//
// Beyond single-file targets, three PROJECT-level kinds are handled here:
//   project-config   — overwrite `.dotzuki-editor.json` (caches reset after write)
//   project-scaffold — lay out a whole new project via scaffoldProject and
//                      switch the editor root to it (revert deletes the new dir)
//   map-create       — create a map directory via the shared createMap helper
//                      (revert deletes the new map dir)
//   map-tilemap      — delete/restore a map's whole authored tilemap artifact
//                      set (map.tmx.json + per-map tileset files); the backup
//                      carries all of them so Revert restores the full set.
// Directory deletes are guarded: only ever recursive-delete a directory this
// same apply path could have created (marker-file + name checks), never a
// generic path.
// ───────────────────────────────────────────────────────────────────────────
import fs from 'fs'
import path from 'path'
import type { ProjectContext } from '../context/projectContext'
import type { ChangeTarget } from './changeSet'
import { scaffoldProject } from '../scaffold'
import { createMap, createMapTmx } from '../api/mapCreate'
import { getProjectRoot, setProjectRootDir, resetConfigCache } from '../api/projectConfig'
import { validateRulesRonWithRuntime } from '../rulesEngine'

export interface ApplyChangeRequest {
  target: ChangeTarget
  /**
   * 'write' (default) validates and applies `after`;
   * 'delete' removes the target file (revert of a create);
   * 'restore' restores an exact `backup` snapshot during Revert without running
   * new-content validation (so repairing a malformed file remains revertible).
   */
  op?: 'write' | 'delete' | 'restore'
  after?: string
  /**
   * The file content the proposal's diff was computed against (`before`): a
   * string for an edit, `null` when the proposal expected to CREATE the file.
   * When provided, applyChange refuses to write if the file has since drifted
   * from it (stale-proposal guard). `undefined` skips the check (e.g. revert).
   */
  expect?: string | null
  /** Bypass the drift check and overwrite anyway. */
  force?: boolean
}

export interface ApplyChangeResult {
  ok: boolean
  /** Previous file content (null if the file did not exist), for Revert. */
  backup: string | null
  /** The applied target file, relative to the project root. */
  path: string
  /** True when the write was refused because the file drifted from `expect`. */
  conflict?: boolean
}

/** The structured payload a project-scaffold proposal carries in `after`. */
interface ScaffoldPayload {
  name: string
  /** Folder slug under the editor root, or an absolute path. */
  dir: string
  templateId: string
  dataRoot?: string
  gfxRoot?: string
}

/** The file names that constitute a map's authored tilemap (dir-relative).
 *  Deleting a tilemap removes exactly this set; the map dir itself (map.json,
 *  objects.json, script.scene, source.png) is untouched. */
const TILEMAP_FILES = ['map.tmx.json', 'tileset.png', 'tileset.tiles.json'] as const

/** Hidden provenance marker written exclusively by `applyMapCreate` so Revert
 *  (`op: 'delete'`) can prove this proposal created the map directory and
 *  never wipe a pre-existing or re-authored map. */
const MAP_CREATE_MARKER = '.dotzuki-map-create.json'
const ALLOWED_MAP_CREATE_FILES = new Set(['map.json', 'map.tmx.json', MAP_CREATE_MARKER])

/**
 * Structured backup payload carried in the result `backup` string of a
 * tilemap delete — the single-string field can only hold ONE file, so the
 * whole set rides here and Revert (a write with this payload in `after`)
 * restores every file, PNG included.
 */
interface TilemapBackup {
  /** map.tmx.json content. */
  tmx: string | null
  /** tileset.png, base64. */
  tilesetPng: string | null
  /** tileset.tiles.json content. */
  tiles: string | null
}

/** Resolve a scaffold target dir the same way the project create route does. */
function scaffoldTargetAbs(dir: string): string {
  const d = String(dir ?? '').trim()
  if (!d) throw new Error('project-scaffold target needs dir')
  if (path.isAbsolute(d)) return path.normalize(d)
  if (!/^[a-z0-9][a-z0-9-]*$/.test(d)) throw new Error(`Invalid directory name: ${d}`)
  return path.join(getProjectRoot(), d)
}

/**
 * Resolve a scaffold target for DELETE (revert-of-create). Applying a scaffold
 * switches the editor root INTO the new project, so a slug would now resolve
 * one level too deep — in that case the scaffolded dir is the root itself.
 */
function scaffoldDeleteAbs(t: ChangeTarget): string {
  const primary = scaffoldTargetAbs(t.dir ?? '')
  if (fs.existsSync(primary)) return primary
  const root = getProjectRoot()
  if (!path.isAbsolute(String(t.dir ?? '')) && path.basename(root) === t.dir) return root
  return primary
}

/** Absolute path of map `<mapsDir>/<name>`, clamped so it cannot escape mapsDir. */
function mapDirAbs(project: ProjectContext, name: string): string {
  if (!name || !/^[A-Za-z0-9_-]+$/.test(name)) throw new Error('map-create target needs a valid map name (A–Z, 0–9, _-)')
  const mc = (project.activity('map')?.config ?? {}) as { mapsDir?: string }
  const base = project.resolveData(mc.mapsDir ?? 'maps')
  const abs = path.resolve(base, path.basename(name))
  if (abs !== base && !abs.startsWith(base + path.sep)) throw new Error('access denied')
  return abs
}

/**
 * Recursively delete a directory THIS apply path created (revert of a
 * scaffold/map-create). Guards against becoming a generic rm -rf: the dir must
 * contain the marker file its creator wrote, and for scaffolds the recorded
 * project name must match when the target carries one.
 */
function removeCreatedDir(abs: string, t: ChangeTarget): void {
  if (!fs.existsSync(abs)) return
  if (!fs.statSync(abs).isDirectory()) throw new Error('not a directory: ' + abs)
  if (t.kind === 'project-scaffold') {
    const marker = path.join(abs, '.dotzuki-editor.json')
    if (!fs.existsSync(marker)) throw new Error('refusing to delete: directory was not created by this proposal')
    if (t.name) {
      let cfgName: unknown
      try { cfgName = JSON.parse(fs.readFileSync(marker, 'utf-8'))?.name }
      catch { throw new Error('refusing to delete: unreadable project config') }
      if (cfgName !== t.name) throw new Error('refusing to delete: project name mismatch')
    }
  } else {
    const markerPath = path.join(abs, MAP_CREATE_MARKER)
    const mapJsonPath = path.join(abs, 'map.json')
    if (
      !fs.existsSync(markerPath) ||
      !fs.statSync(markerPath).isFile() ||
      !fs.existsSync(mapJsonPath) ||
      !fs.statSync(mapJsonPath).isFile()
    ) {
      throw new Error('refusing to delete: directory was not created by this proposal')
    }
    const dirName = path.basename(abs)
    let marker: any
    let mapMeta: any
    try {
      marker = JSON.parse(fs.readFileSync(markerPath, 'utf-8'))
      mapMeta = JSON.parse(fs.readFileSync(mapJsonPath, 'utf-8'))
    } catch {
      throw new Error('refusing to delete: unreadable map creation marker')
    }
    if (
      marker?.createdBy !== 'applyChange:map-create' ||
      marker?.name !== dirName ||
      (t.map && marker?.name !== t.map) ||
      mapMeta?.name !== dirName
    ) {
      throw new Error('refusing to delete: map creation marker mismatch')
    }
    const entries = fs.readdirSync(abs)
    if (entries.some((entry) => !ALLOWED_MAP_CREATE_FILES.has(entry))) {
      throw new Error('refusing to delete: map directory contains authored files beyond initial creation')
    }
  }
  fs.rmSync(abs, { recursive: true, force: true })
}

function resolveTargetPath(project: ProjectContext, t: ChangeTarget): string {
  switch (t.kind) {
    case 'story':
      if (!t.storyKind || !t.id) throw new Error('story target needs storyKind + id')
      return project.storyRecordPath(t.storyKind, t.id)
    case 'data':
      if (!t.table || !t.id) throw new Error('data target needs table + id')
      return project.dataRecordPath(t.table, t.id)
    case 'scene':
      if (!t.scene) throw new Error('scene target needs scene')
      return project.sceneAbsPath(t.scene)
    case 'gui':
      if (!t.name) throw new Error('gui target needs name')
      return project.guiAbsPath(t.name)
    case 'map':
      if (!t.map) throw new Error('map target needs map')
      return project.mapObjectsPath(t.map)
    case 'map-tiles':
      if (!t.map) throw new Error('map-tiles target needs map')
      return project.mapTmxPath(t.map)
    case 'map-tilemap':
      if (!t.map) throw new Error('map-tilemap target needs map')
      return project.mapTmxPath(t.map)
    case 'rules':
      return project.rulesAbsPath()
    case 'audio':
      if (!t.file && !t.path) throw new Error('audio target needs file')
      return project.audioTrackPath(t.file ?? String(t.path).replace(/^audio\//, ''))
    case 'project-config':
      return project.configFile()
    case 'project-scaffold':
      return scaffoldTargetAbs(t.dir ?? '')
    case 'map-create':
      return mapDirAbs(project, t.map ?? '')
    default:
      throw new Error('unknown target kind: ' + (t as ChangeTarget).kind)
  }
}

function isPlainObject(v: unknown): v is Record<string, any> {
  return v !== null && typeof v === 'object' && !Array.isArray(v)
}

function isU8(v: unknown): boolean {
  return typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 0xff
}

function isU16(v: unknown): boolean {
  return typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 0xffff
}

const VALID_HW_CHANNELS = new Set(['pulse1', 'pulse2', 'wave', 'noise'])

/**
 * Validate a parsed JSON value against `dotzuki_audio::format::TrackDef`
 * (`id`, `kind`, optional `name` & `u16` `tempo`, `channels: ChannelDef[]`,
 * and every `AudioCommand` variant + integer bounds). Returns `null` when
 * valid, or a descriptive error message when deserialization would fail in
 * `dotzuki-runner/src/audio.rs::load_library`.
 */
export function validateTrackDefJson(parsed: unknown): string | null {
  if (!isPlainObject(parsed)) {
    return 'Audio track must be a JSON object'
  }
  if (typeof parsed.id !== 'string' || parsed.id.trim().length === 0) {
    return 'Audio track requires a non-empty string "id"'
  }
  if (parsed.kind !== 'music' && parsed.kind !== 'sfx') {
    return 'Audio track requires "kind" ("music" | "sfx")'
  }
  if (parsed.name !== undefined && parsed.name !== null && typeof parsed.name !== 'string') {
    return 'Audio track "name" must be a string or null'
  }
  if (parsed.tempo !== undefined && !isU16(parsed.tempo)) {
    return 'Audio track "tempo" must be an integer in 0..65535'
  }
  if (!Array.isArray(parsed.channels)) {
    return 'Audio track requires a "channels" array'
  }
  for (let ci = 0; ci < parsed.channels.length; ci++) {
    const ch = parsed.channels[ci]
    if (!isPlainObject(ch)) {
      return `channels[${ci}] must be an object with "hw" and "commands"`
    }
    if (typeof ch.hw !== 'string' || !VALID_HW_CHANNELS.has(ch.hw)) {
      return `channels[${ci}].hw must be one of "pulse1", "pulse2", "wave", "noise"`
    }
    if (!Array.isArray(ch.commands)) {
      return `channels[${ci}].commands must be an array`
    }
    for (let ki = 0; ki < ch.commands.length; ki++) {
      const cmd = ch.commands[ki]
      const loc = `channels[${ci}].commands[${ki}]`
      if (!isPlainObject(cmd) || typeof cmd.type !== 'string') {
        return `${loc} must be an object with a string "type"`
      }
      switch (cmd.type) {
        case 'note':
          if (!isU8(cmd.pitch) || !isU8(cmd.length)) return `${loc} ("note") requires u8 "pitch" and u8 "length"`
          break
        case 'drum_note':
          if (!isU8(cmd.length) || !isU8(cmd.instrument)) return `${loc} ("drum_note") requires u8 "length" and u8 "instrument"`
          break
        case 'rest':
          if (!isU8(cmd.length)) return `${loc} ("rest") requires u8 "length"`
          break
        case 'note_type':
          if (!isU8(cmd.speed) || !isU8(cmd.param)) return `${loc} ("note_type") requires u8 "speed" and u8 "param"`
          break
        case 'octave':
        case 'duty_cycle':
        case 'stereo_panning':
        case 'unknown_ef':
        case 'volume':
        case 'duty_cycle_pattern':
          if (!isU8(cmd.value)) return `${loc} ("${cmd.type}") requires u8 "value"`
          break
        case 'tempo':
          if (!isU16(cmd.value)) return `${loc} ("tempo") requires u16 "value"`
          break
        case 'vibrato':
          if (!isU8(cmd.delay) || !isU8(cmd.depth_rate)) return `${loc} ("vibrato") requires u8 "delay" and u8 "depth_rate"`
          break
        case 'pitch_slide':
          if (!isU8(cmd.length_modifier) || !isU8(cmd.octave_pitch)) return `${loc} ("pitch_slide") requires u8 "length_modifier" and u8 "octave_pitch"`
          break
        case 'sound_call':
          if (!isU16(cmd.offset)) return `${loc} ("sound_call") requires u16 "offset"`
          break
        case 'sound_loop':
          if (!isU8(cmd.count) || !isU16(cmd.offset)) return `${loc} ("sound_loop") requires u8 "count" and u16 "offset"`
          break
        case 'pitch_sweep':
          if (!isU8(cmd.param)) return `${loc} ("pitch_sweep") requires u8 "param"`
          break
        case 'sfx_square_note':
          if (!isU8(cmd.length) || !isU8(cmd.volume_envelope) || !isU16(cmd.frequency)) {
            return `${loc} ("sfx_square_note") requires u8 "length", u8 "volume_envelope", and u16 "frequency"`
          }
          break
        case 'sfx_noise_note':
          if (!isU8(cmd.length) || !isU8(cmd.volume_envelope) || !isU8(cmd.noise_params)) {
            return `${loc} ("sfx_noise_note") requires u8 "length", u8 "volume_envelope", and u8 "noise_params"`
          }
          break
        case 'toggle_perfect_pitch':
        case 'execute_music':
        case 'sound_ret':
        case 'end_of_data':
          break
        default:
          return `${loc}: unknown AudioCommand type "${cmd.type}"`
      }
    }
  }
  return null
}

export function applyChange(project: ProjectContext, req: ApplyChangeRequest): ApplyChangeResult {
  // Revert of a scaffold: resolve against the pre-switch location (the root
  // moved INTO the new project when the scaffold was applied).
  if (req.op === 'delete' && req.target.kind === 'project-scaffold') {
    const abs = scaffoldDeleteAbs(req.target)
    removeCreatedDir(abs, req.target)
    if (getProjectRoot() === abs) setProjectRootDir(path.dirname(abs))
    return { ok: true, backup: null, path: abs }
  }

  const abs = resolveTargetPath(project, req.target)

  if (req.op === 'delete') {
    if (req.target.kind === 'map-create') {
      // Revert of a create: recursively remove the new map dir (guarded).
      removeCreatedDir(abs, req.target)
      return { ok: true, backup: null, path: path.relative(project.root, abs) }
    }
    if (req.target.kind === 'map-tilemap') {
      // Delete the map's authored tilemap (tmx + per-map tileset), keeping the
      // map itself. Backs up the whole set so Revert restores every file.
      return deleteMapTilemap(project, req.target, req.expect, req.force)
    }
    const backup = fs.existsSync(abs) && fs.statSync(abs).isFile() ? fs.readFileSync(abs, 'utf-8') : null
    if (fs.existsSync(abs)) fs.unlinkSync(abs)
    if (req.target.kind === 'project-config') { resetConfigCache(); project.resetConfigCache() }
    return { ok: true, backup, path: path.relative(project.root, abs) }
  }

  if (typeof req.after !== 'string') throw new Error('after content is required for a write')

  if (req.op === 'restore') {
    if (req.target.kind === 'map-tilemap') return restoreMapTilemap(project, req.target, req.after)
    if (req.target.kind === 'project-scaffold' || req.target.kind === 'map-create') {
      throw new Error(`cannot restore directory creation target "${req.target.kind}" with op="restore"; use op="delete"`)
    }
    const prev = fs.existsSync(abs) && fs.statSync(abs).isFile() ? fs.readFileSync(abs, 'utf-8') : null
    const relPath = path.relative(project.root, abs)
    fs.mkdirSync(path.dirname(abs), { recursive: true })
    fs.writeFileSync(abs, req.after, 'utf-8')
    if (req.target.kind === 'project-config') { resetConfigCache(); project.resetConfigCache() }
    return { ok: true, backup: prev, path: relPath }
  }

  if (req.target.kind === 'project-scaffold') return applyScaffold(abs, req)
  if (req.target.kind === 'map-create') return applyMapCreate(project, abs, req)
  if (req.target.kind === 'map-tilemap') return restoreMapTilemap(project, req.target, req.after)

  if (req.target.kind === 'rules') {
    const diags = validateRulesRonWithRuntime(req.after)
    if (diags.length > 0) {
      throw new Error(`Invalid rules.ron: ${diags.join('; ')}`)
    }
  }
  if (req.target.kind === 'audio') {
    let parsed: unknown
    try { parsed = JSON.parse(req.after) } catch { throw new Error('Audio track must be valid JSON') }
    const trackErr = validateTrackDefJson(parsed)
    if (trackErr) {
      throw new Error(trackErr)
    }
  }

  const backup = fs.existsSync(abs) && fs.statSync(abs).isFile() ? fs.readFileSync(abs, 'utf-8') : null
  const relPath = path.relative(project.root, abs)

  // Stale-proposal guard: if the caller told us what the file looked like when
  // the diff was built (`expect`) and it has since drifted, refuse rather than
  // silently clobber the intervening change. `force` overrides.
  if (!req.force && req.expect !== undefined && backup !== req.expect) {
    return { ok: false, conflict: true, backup, path: relPath }
  }

  fs.mkdirSync(path.dirname(abs), { recursive: true })
  fs.writeFileSync(abs, req.after, 'utf-8')
  if (req.target.kind === 'project-config') { resetConfigCache(); project.resetConfigCache() }
  return { ok: true, backup, path: relPath }
}

/** Apply a project-scaffold proposal: scaffold the project, switch root to it. */
function applyScaffold(abs: string, req: ApplyChangeRequest): ApplyChangeResult {
  let payload: ScaffoldPayload
  try { payload = JSON.parse(req.after!) } catch { throw new Error('project-scaffold needs a JSON payload in after') }
  if (!payload?.name || !payload?.templateId) throw new Error('project-scaffold payload needs name + templateId')

  // Same rule as the create route: never scaffold into a non-empty directory.
  if (fs.existsSync(abs) && fs.statSync(abs).isDirectory() && fs.readdirSync(abs).length > 0) {
    return { ok: false, conflict: true, backup: null, path: abs }
  }

  scaffoldProject(abs, {
    name: String(payload.name),
    templateId: String(payload.templateId),
    dataRoot: payload.dataRoot,
    gfxRoot: payload.gfxRoot,
  })
  setProjectRootDir(abs)
  return { ok: true, backup: null, path: abs }
}

/** Apply a map-create proposal: create the map dir via the shared helper. */
function applyMapCreate(project: ProjectContext, abs: string, req: ApplyChangeRequest): ApplyChangeResult {
  const dirExistedNonEmpty =
    fs.existsSync(abs) && (!fs.statSync(abs).isDirectory() || fs.readdirSync(abs).length > 0)
  // Stale-proposal guard: the proposal expected to CREATE the map (before=null),
  // so any non-empty existing map directory (map.json, objects.json, map.tmx.json,
  // script.scene, etc.) is a collision, not something to overwrite.
  if (!req.force && req.expect === null && dirExistedNonEmpty) {
    return { ok: false, conflict: true, backup: null, path: path.relative(project.root, abs) }
  }
  const mapName = path.basename(abs)
  createMap(project, { name: mapName })
  // Optional blank tilemap: the proposal's payload may carry width/height.
  try {
    const payload = req.after ? JSON.parse(req.after) : null
    if (payload && (Number(payload.width) > 0 || Number(payload.height) > 0)) {
      createMapTmx(project, { name: mapName, width: Number(payload.width), height: Number(payload.height) })
    }
  } catch (e) {
    throw new Error('map-create tilemap failed: ' + (e as Error).message)
  }
  if (!dirExistedNonEmpty) {
    fs.writeFileSync(
      path.join(abs, MAP_CREATE_MARKER),
      JSON.stringify({ createdBy: 'applyChange:map-create', name: mapName }, null, 2) + '\n',
      'utf-8',
    )
  }
  return { ok: true, backup: null, path: path.relative(project.root, abs) }
}

/**
 * Delete a map's authored tilemap artifact set (TILEMAP_FILES), keeping the map
 * directory itself. The tmx content rides in `backup` alongside the tileset
 * files so a later write-with-backup restores the whole set. `expect`, when
 * provided, is the tmx content the proposal's diff was built against — a drift
 * (someone edited the tilemap since) refuses the delete, same as the write path.
 */
function deleteMapTilemap(project: ProjectContext, t: ChangeTarget, expect: string | null | undefined, force: boolean | undefined): ApplyChangeResult {
  const tmxAbs = project.mapTmxPath(t.map ?? '')
  const dir = path.dirname(tmxAbs)
  if (!fs.existsSync(tmxAbs) || !fs.statSync(tmxAbs).isFile()) {
    throw new Error(`map "${t.map}" has no tilemap (map.tmx.json) to delete`)
  }
  const readText = (f: string) => (fs.existsSync(f) && fs.statSync(f).isFile() ? fs.readFileSync(f, 'utf-8') : null)
  const readBin = (f: string) => (fs.existsSync(f) && fs.statSync(f).isFile() ? fs.readFileSync(f) : null)

  const curTmx = readText(tmxAbs)
  if (!force && expect !== undefined && curTmx !== expect) {
    return { ok: false, conflict: true, backup: curTmx, path: path.relative(project.root, tmxAbs) }
  }
  const pngRaw = readBin(path.join(dir, 'tileset.png'))
  const backup: TilemapBackup = {
    tmx: curTmx,
    tilesetPng: pngRaw ? pngRaw.toString('base64') : null,
    tiles: readText(path.join(dir, 'tileset.tiles.json')),
  }
  for (const f of TILEMAP_FILES) {
    const abs = path.join(dir, f)
    if (fs.existsSync(abs) && fs.statSync(abs).isFile()) fs.unlinkSync(abs)
  }
  return { ok: true, backup: JSON.stringify(backup), path: path.relative(project.root, tmxAbs) }
}

/**
 * Restore a deleted tilemap set from the structured backup the delete returned
 * (`after` carries the TilemapBackup JSON). This is the Revert path: no drift
 * guard, and it refuses only when the map directory itself is gone.
 */
function restoreMapTilemap(project: ProjectContext, t: ChangeTarget, after: string): ApplyChangeResult {
  const tmxAbs = project.mapTmxPath(t.map ?? '')
  const dir = path.dirname(tmxAbs)
  if (!fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) {
    throw new Error(`map "${t.map}" no longer exists — cannot restore its tilemap`)
  }
  let b: TilemapBackup
  try { b = JSON.parse(after) } catch { throw new Error('tilemap restore needs the structured backup payload in after') }
  if (b?.tmx != null) fs.writeFileSync(path.join(dir, 'map.tmx.json'), b.tmx, 'utf-8')
  if (b?.tilesetPng) fs.writeFileSync(path.join(dir, 'tileset.png'), Buffer.from(b.tilesetPng, 'base64'))
  if (b?.tiles != null) fs.writeFileSync(path.join(dir, 'tileset.tiles.json'), b.tiles, 'utf-8')
  return { ok: true, backup: null, path: path.relative(project.root, tmxAbs) }
}
