import fs from 'node:fs'
import path from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { PNG } from 'pngjs'
import { loadConfig, resolveDataPath } from '../projectConfig'
import { readBody, parseUrl, sendJson, sendError } from '../http'
import { validateArt, artImagePaths, type NativeMapArt, type ArtLibraryEntry } from '../../../src/lib/nativeMapArt'

const revision = (bytes: Buffer | string) => createHash('sha256').update(bytes).digest('hex')
function containedFile(root: string, candidate: string): string {
  const real = fs.realpathSync(candidate)
  const rel = path.relative(fs.realpathSync(root), real)
  if (rel === '..' || rel.startsWith('..' + path.sep) || path.isAbsolute(rel)) throw Error('Asset is outside the project data root')
  return real
}
function validateImages(art: NativeMapArt, dir: string, root: string, map: any): void {
  const sizes = new Map<string, [number, number]>()
  for (const image of artImagePaths(art)) {
    const file = containedFile(root, path.resolve(dir, image))
    const png = PNG.sync.read(fs.readFileSync(file))
    if (png.width % art.pixels_per_unit || png.height % art.pixels_per_unit) throw Error('Image dimensions must align to density: ' + image)
    sizes.set(image, [png.width, png.height])
  }
  const expected = [map.width * map.tilewidth * art.pixels_per_unit, map.height * map.tileheight * art.pixels_per_unit]
  if (JSON.stringify(sizes.get(art.ground)) !== JSON.stringify(expected)) throw Error('Ground must cover the complete map at its art density')
  if (art.water_mask && JSON.stringify(sizes.get(art.water_mask)) !== JSON.stringify(expected)) throw Error('Water mask must match the ground dimensions')
}

/** Native scenery is saved separately from terrain, events, and collision. */
export function registerMapArt(server: any): void {
  server.middlewares.use('/api/map-art', async (req: any, res: any) => {
    try {
      const url = parseUrl(req), name = url.searchParams.get('name') ?? ''
      if (!/^[A-Za-z0-9_-]+$/.test(name)) return sendError(res, 'Invalid map name', 400)
      const cfg = loadConfig(), activity = cfg.activities.find(a => a.type === 'map')
      if (!activity) return sendError(res, 'No map activity configured', 400)
      const root = resolveDataPath(''), dir = resolveDataPath(path.join((activity.config as any).mapsDir, name))
      const mapFile = containedFile(root, path.join(dir, 'map.tmx.json'))
      const map = JSON.parse(fs.readFileSync(mapFile, 'utf8'))

      if (req.method === 'POST') {
        // Initialize `art.json` + a map-sized `ground.png` exclusively when none exists yet.
        containedFile(root, dir)
        const rawArtPath = path.join(dir, 'art.json')
        if (fs.lstatSync(rawArtPath, { throwIfNoEntry: false })) {
          return sendError(res, 'art.json already exists for this map', 409)
        }
        const bodyRaw = await readBody(req)
        const opts = bodyRaw ? JSON.parse(bodyRaw) : {}
        const rawPpu = opts.pixels_per_unit ?? opts.pixelsPerUnit
        let ppu = 1
        if (rawPpu !== undefined) {
          const parsedPpu = Number(rawPpu)
          if (![1, 2, 3, 4].includes(parsedPpu)) {
            throw Error('Unsupported art version or density')
          }
          ppu = parsedPpu
        }
        // Re-check after awaiting body and serialize concurrent initializations per map.
        if (fs.lstatSync(rawArtPath, { throwIfNoEntry: false })) {
          return sendError(res, 'art.json already exists for this map', 409)
        }
        const lockPath = path.join(dir, '.art-init.lock')
        try {
          fs.writeFileSync(lockPath, String(process.pid), { flag: 'wx' })
        } catch (err) {
          if ((err as NodeJS.ErrnoException)?.code === 'EEXIST') {
            return sendError(res, 'art.json already exists or is being initialized for this map', 409)
          }
          throw err
        }
        const pxW = map.width * map.tilewidth * ppu
        const pxH = map.height * map.tileheight * ppu
        const groundPath = path.join(dir, 'ground.png')
        let createdGround = false
        try {
          if (fs.lstatSync(rawArtPath, { throwIfNoEntry: false })) {
            return sendError(res, 'art.json already exists for this map', 409)
          }
          const groundExisted = Boolean(fs.lstatSync(groundPath, { throwIfNoEntry: false }))
          if (!groundExisted) {
            const png = new PNG({ width: pxW, height: pxH })
            // Bake ground layer from tileset.png when available, preserving Tiled
            // horizontal/vertical flip flags identically to `layer_renderer::effective_pixel`.
            const tilesetPath = path.join(dir, 'tileset.png')
            const groundLayer = (map.layers ?? []).find((l: any) => l.name === 'ground' && Array.isArray(l.data))
            let baked = false
            if (groundLayer && fs.existsSync(tilesetPath)) {
              try {
                const ts = PNG.sync.read(fs.readFileSync(tilesetPath))
                const tw = map.tilewidth, th = map.tileheight
                const cols = Math.max(1, Math.floor(ts.width / tw))
                for (let ty = 0; ty < map.height; ty++) {
                  for (let tx = 0; tx < map.width; tx++) {
                    const rawGid = (Number(groundLayer.data[ty * map.width + tx]) || 0) >>> 0
                    const flipH = (rawGid & 0x80000000) !== 0
                    const flipV = (rawGid & 0x40000000) !== 0
                    const gid = rawGid & 0x1fffffff
                    if (gid <= 0) continue
                    const slot = gid - 1
                    const sx0 = (slot % cols) * tw
                    const sy0 = Math.floor(slot / cols) * th
                    for (let py = 0; py < th * ppu; py++) {
                      const tilePy = Math.floor(py / ppu)
                      const effPy = flipV ? th - 1 - tilePy : tilePy
                      const sy = sy0 + effPy
                      if (sy < 0 || sy >= ts.height) continue
                      for (let px = 0; px < tw * ppu; px++) {
                        const tilePx = Math.floor(px / ppu)
                        const effPx = flipH ? tw - 1 - tilePx : tilePx
                        const sx = sx0 + effPx
                        if (sx < 0 || sx >= ts.width) continue
                        const si = (sy * ts.width + sx) * 4
                        const di = ((ty * th * ppu + py) * pxW + (tx * tw * ppu + px)) * 4
                        png.data[di] = ts.data[si]
                        png.data[di + 1] = ts.data[si + 1]
                        png.data[di + 2] = ts.data[si + 2]
                        png.data[di + 3] = ts.data[si + 3]
                      }
                    }
                  }
                }
                baked = true
              } catch { /* fallback fill below */ }
            }
            if (!baked) {
              for (let i = 0; i < png.data.length; i += 4) {
                png.data[i] = 0x4c; png.data[i + 1] = 0xa6; png.data[i + 2] = 0x52; png.data[i + 3] = 255
              }
            }
            try {
              fs.writeFileSync(groundPath, PNG.sync.write(png), { flag: 'wx' })
              createdGround = true
            } catch (err) {
              if ((err as NodeJS.ErrnoException)?.code !== 'EEXIST') throw err
            }
          }
          const initialArt: NativeMapArt = {
            version: 1,
            pixels_per_unit: ppu,
            ground: 'ground.png',
            components: [],
          }
          validateArt(initialArt)
          validateImages(initialArt, dir, root, map)
          const content = JSON.stringify(initialArt, null, 2) + '\n'
          try {
            fs.writeFileSync(rawArtPath, content, { encoding: 'utf8', flag: 'wx' })
          } catch (err) {
            if ((err as NodeJS.ErrnoException)?.code === 'EEXIST') {
              return sendError(res, 'art.json already exists for this map', 409)
            }
            throw err
          }
          return sendJson(res, { ok: true, art: initialArt, revision: revision(content) })
        } catch (err) {
          if (createdGround && !fs.lstatSync(rawArtPath, { throwIfNoEntry: false })) {
            try { fs.unlinkSync(groundPath) } catch { /* ignore */ }
          }
          throw err
        } finally {
          try { fs.unlinkSync(lockPath) } catch { /* ignore */ }
        }
      }

      const file = containedFile(root, path.join(dir, 'art.json'))
      const bytes = fs.readFileSync(file), currentRevision = revision(bytes)
      const current: unknown = JSON.parse(bytes.toString('utf8'))
      validateArt(current)
      const tiles = cfg.activities.find(a => (a.type as string) === 'tiles')
      const library: ArtLibraryEntry[] = []
      if (tiles) {
        const groups = resolveDataPath(path.join(String(tiles.config.tilesDir), 'groups'))
        const index = path.join(groups, 'groups.json')
        if (fs.existsSync(index)) for (const g of JSON.parse(fs.readFileSync(index, 'utf8')).groups ?? []) {
          if (typeof g.id !== 'string' || path.basename(g.id) !== g.id) continue
          library.push({ id: g.id, name: g.name || g.id, image: path.relative(dir, path.join(groups, g.id + '.png')).split(path.sep).join('/') })
        }
      }
      if (req.method === 'GET') {
        const image = url.searchParams.get('image')
        if (image !== null) {
          // Only images declared by this map are exposed, including sibling asset directories.
          if (!artImagePaths(current).includes(image) && !library.some(g => g.image === image)) return sendError(res, 'Image is not part of this map or its library', 404)
          const asset = containedFile(root, path.resolve(dir, image))
          res.writeHead(200, { 'Content-Type': 'image/png', 'Cache-Control': 'no-cache' })
          return res.end(fs.readFileSync(asset))
        }
        validateImages(current, dir, root, map)
        const objectsFile = path.join(dir, 'objects.json')
        const objects = fs.existsSync(objectsFile) ? JSON.parse(fs.readFileSync(containedFile(root, objectsFile), 'utf8')) : {}
        return sendJson(res, { art: current, revision: currentRevision, library, objects, geometry: {
          width: map.width, height: map.height, tilewidth: map.tilewidth, tileheight: map.tileheight,
          collision: map.layers.find((l: any) => l.name === 'collision')?.data ?? [],
        } })
      }
      if (req.method === 'PUT') {
        const input = JSON.parse(await readBody(req))
        // Recheck after the asynchronous body read so concurrent saves cannot race.
        if (input.revision !== revision(fs.readFileSync(file))) return sendError(res, 'The art file changed on disk. Reload before saving.', 409)
        validateArt(input.art)
        validateImages(input.art, dir, root, map)
        const content = JSON.stringify(input.art, null, 2) + '\n'
        const temporary = path.join(dir, '.art-' + randomUUID() + '.tmp')
        try { fs.writeFileSync(temporary, content); fs.renameSync(temporary, file) }
        finally { if (fs.existsSync(temporary)) fs.unlinkSync(temporary) }
        return sendJson(res, { revision: revision(content) })
      }
      return sendError(res, 'Method not allowed', 405)
    } catch (e) { return sendError(res, (e as Error).message, 400) }
  })
}
