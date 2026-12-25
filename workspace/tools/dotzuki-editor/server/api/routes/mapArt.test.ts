import { describe, expect, it } from 'vitest'
import fs from 'node:fs'
import path from 'node:path'
import { PNG } from 'pngjs'
import { registerMapArt } from './mapArt'
import { call, makeServer, mockReq, useTempProject, writeProjectConfig } from '../testUtils'

const root = useTempProject('dotzuki-native-art-')
function png(file: string, width: number, height: number): void {
  const image = new PNG({ width, height }); image.data.fill(180)
  fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, PNG.sync.write(image))
}
function fixture() {
  writeProjectConfig(root(), { activities: [
    { id: 'maps', type: 'map', config: { mapsDir: 'maps' } },
    { id: 'tiles', type: 'tiles', config: { tilesDir: 'tiles' } },
  ] })
  const dir = path.join(root(), 'data/maps/Test'), assets = path.join(root(), 'data/tiles/groups')
  fs.mkdirSync(dir, { recursive: true })
  png(path.join(assets, 'ground.png'), 128, 96); png(path.join(assets, 'tree.png'), 32, 64)
  png(path.join(assets, 'pot.png'), 32, 32)
  fs.writeFileSync(path.join(assets, 'groups.json'), JSON.stringify({ groups: [{ id: 'pot', name: 'Pot' }] }))
  const map = { width: 4, height: 3, tilewidth: 16, tileheight: 16, layers: [{ name: 'collision', data: [1, ...Array(11).fill(0)] }] }
  const art = { version: 1, pixels_per_unit: 2, ground: '../../tiles/groups/ground.png',
    author_note: 'keep this', components: [{ image: '../../tiles/groups/tree.png', x: 16, y: 0, foot_y: 16, layer: 'depth', label: 'keep object metadata' }] }
  fs.writeFileSync(path.join(dir, 'map.tmx.json'), JSON.stringify(map))
  fs.writeFileSync(path.join(dir, 'events.json'), '{"barriers":[]}')
  fs.writeFileSync(path.join(dir, 'art.json'), JSON.stringify(art))
  const server = makeServer(); registerMapArt(server)
  const request = (method: string, body?: unknown, suffix = '') => call(server.routes, '/api/map-art', mockReq(method, body, '/api/map-art?name=Test' + suffix))
  return { dir, assets, art, request }
}
describe('native map art persistence', () => {
  it('roundtrips edited native positions and extra fields without rewriting terrain or events', async () => {
    const f = fixture(), beforeMap = fs.readFileSync(path.join(f.dir, 'map.tmx.json')), beforeEvents = fs.readFileSync(path.join(f.dir, 'events.json'))
    const loaded = (await f.request('GET')).json()
    expect(loaded.geometry.collision[0]).toBe(1)
    expect(loaded.library[0].image).toBe('../../tiles/groups/pot.png')
    loaded.art.components[0].y = 8; loaded.art.components[0].foot_y = 24
    const result = await f.request('PUT', { art: loaded.art, revision: loaded.revision })
    expect(result.status).toBe(200)
    const after = (await f.request('GET')).json()
    expect(after.revision).not.toBe(loaded.revision)
    expect(after.art).toEqual(loaded.art)
    expect(fs.readFileSync(path.join(f.dir, 'map.tmx.json'))).toEqual(beforeMap)
    expect(fs.readFileSync(path.join(f.dir, 'events.json'))).toEqual(beforeEvents)
  })
  it('rejects stale revisions instead of overwriting external edits', async () => {
    const f = fixture(), loaded = (await f.request('GET')).json()
    fs.appendFileSync(path.join(f.dir, 'art.json'), '\n')
    expect((await f.request('PUT', loaded)).status).toBe(409)
    expect(fs.readFileSync(path.join(f.dir, 'art.json'), 'utf8').endsWith('\n')).toBe(true)
  })
  it('rejects missing or incorrectly sized images and leaves the original bytes intact', async () => {
    const f = fixture(), loaded = (await f.request('GET')).json(), before = fs.readFileSync(path.join(f.dir, 'art.json'))
    for (const ground of ['missing.png', '../../tiles/groups/tree.png']) {
      expect((await f.request('PUT', { ...loaded, art: { ...loaded.art, ground } })).status).toBe(400)
      expect(fs.readFileSync(path.join(f.dir, 'art.json'))).toEqual(before)
    }
    expect((await f.request('PUT', { ...loaded, art: { ...loaded.art, water_mask: '../../tiles/groups/tree.png' } })).status).toBe(400)
  })
  it('serves a library image before placement and accepts it as a new component', async () => {
    const f = fixture(), loaded = (await f.request('GET')).json(), image = loaded.library[0].image
    const asset = await f.request('GET', undefined, '&image=' + encodeURIComponent(image))
    expect(asset.status).toBe(200)
    expect(PNG.sync.read(asset.body).width).toBe(32)
    loaded.art.components.push({ image, x: 32, y: 16, foot_y: 16, layer: 'depth' })
    expect((await f.request('PUT', loaded)).status).toBe(200)
  })
  it('rejects unlisted images and symlinks outside the configured data root', async () => {
    const f = fixture()
    expect((await f.request('GET', undefined, '&image=' + encodeURIComponent('../../../secret.png'))).status).toBe(404)
    const outside = path.join(root(), 'outside.png'); png(outside, 128, 96)
    fs.unlinkSync(path.join(f.assets, 'ground.png')); fs.symlinkSync(outside, path.join(f.assets, 'ground.png'))
    expect((await f.request('GET')).status).toBe(400)
    expect((await f.request('GET', undefined, '&image=' + encodeURIComponent(f.art.ground))).status).toBe(400)
  })
  it('initializes map art at non-default density and rejects pre-existing mismatched ground.png before writing art.json', async () => {
    const f = fixture()
    const freshDir = path.join(root(), 'data/maps/Fresh')
    fs.mkdirSync(freshDir, { recursive: true })
    fs.writeFileSync(
      path.join(freshDir, 'map.tmx.json'),
      JSON.stringify({ width: 4, height: 3, tilewidth: 16, tileheight: 16, layers: [] }),
    )
    const server = makeServer()
    registerMapArt(server)
    const reqFresh = (method: string, body?: unknown) =>
      call(server.routes, '/api/map-art', mockReq(method, body, '/api/map-art?name=Fresh'))

    // Pre-seed a wrong-sized `ground.png` (10×10 instead of 128×96 for density 2):
    // POST must fail with 400 and MUST NOT leave `art.json` behind (no 409 lockout)!
    png(path.join(freshDir, 'ground.png'), 10, 10)
    const badInit = await reqFresh('POST', { pixels_per_unit: 2 })
    expect(badInit.status).toBe(400)
    expect(fs.existsSync(path.join(freshDir, 'art.json'))).toBe(false)

    // Also test corrupt non-PNG `ground.png`
    fs.writeFileSync(path.join(freshDir, 'ground.png'), 'not-a-png')
    const corruptInit = await reqFresh('POST', { pixels_per_unit: 2 })
    expect(corruptInit.status).toBe(400)
    expect(fs.existsSync(path.join(freshDir, 'art.json'))).toBe(false)

    // Remove the broken `ground.png` and initialize with non-default `pixels_per_unit: 2`:
    // POST creates a 128×96 `ground.png` + `art.json`, and subsequent GET succeeds!
    fs.unlinkSync(path.join(freshDir, 'ground.png'))
    const okInit = await reqFresh('POST', { pixels_per_unit: 2 })
    expect(okInit.status).toBe(200)
    expect(okInit.json().art.pixels_per_unit).toBe(2)
    const bakedPng = PNG.sync.read(fs.readFileSync(path.join(freshDir, 'ground.png')))
    expect([bakedPng.width, bakedPng.height]).toEqual([128, 96])
    const loaded = await reqFresh('GET')
    expect(loaded.status).toBe(200)
    expect(loaded.json().art.pixels_per_unit).toBe(2)
    void f
  })

  it('exclusively creates art.json/ground.png under concurrency or dangling symlinks and preserves Tiled flip flags when baking', async () => {
    const f = fixture()
    const server = makeServer()
    registerMapArt(server)

    // 1. Dangling symlink at `art.json` must return 409 and never follow the symlink target!
    const symDir = path.join(root(), 'data/maps/SymMap')
    const symlinkTarget = path.join(root(), 'dangling-target.json')
    fs.mkdirSync(symDir, { recursive: true })
    fs.writeFileSync(
      path.join(symDir, 'map.tmx.json'),
      JSON.stringify({ width: 2, height: 2, tilewidth: 2, tileheight: 2, layers: [] }),
    )
    fs.symlinkSync(symlinkTarget, path.join(symDir, 'art.json'))
    const symRes = await call(
      server.routes,
      '/api/map-art',
      mockReq('POST', { pixels_per_unit: 1 }, '/api/map-art?name=SymMap'),
    )
    expect(symRes.status).toBe(409)
    expect(fs.existsSync(symlinkTarget)).toBe(false)

    // 2. Concurrent POST initializations + flipped ground GIDs (`0x80000001` H-flip,
    //    `0x40000001` V-flip, `0xc0000001` H+V flip) at `pixels_per_unit: 2`:
    const flipDir = path.join(root(), 'data/maps/FlipRace')
    fs.mkdirSync(flipDir, { recursive: true })
    const ts = new PNG({ width: 2, height: 2 })
    const setPx = (img: PNG, x: number, y: number, r: number, g: number, b: number) => {
      const idx = (y * img.width + x) * 4
      img.data[idx] = r
      img.data[idx + 1] = g
      img.data[idx + 2] = b
      img.data[idx + 3] = 255
    }
    // Tile 1 quadrants: (0,0)=Red, (1,0)=Green, (0,1)=Blue, (1,1)=Yellow
    setPx(ts, 0, 0, 255, 0, 0)
    setPx(ts, 1, 0, 0, 255, 0)
    setPx(ts, 0, 1, 0, 0, 255)
    setPx(ts, 1, 1, 255, 255, 0)
    fs.writeFileSync(path.join(flipDir, 'tileset.png'), PNG.sync.write(ts))
    fs.writeFileSync(
      path.join(flipDir, 'map.tmx.json'),
      JSON.stringify({
        width: 2,
        height: 2,
        tilewidth: 2,
        tileheight: 2,
        layers: [
          {
            name: 'ground',
            data: [
              1, // (0,0) unflipped
              (0x80000000 | 1) >>> 0, // (1,0) H-flip
              (0x40000000 | 1) >>> 0, // (0,1) V-flip
              (0xc0000000 | 1) >>> 0, // (1,1) H+V-flip
            ],
          },
        ],
      }),
    )

    const [r1, r2] = await Promise.all([
      call(
        server.routes,
        '/api/map-art',
        mockReq('POST', { pixels_per_unit: 2 }, '/api/map-art?name=FlipRace'),
      ),
      call(
        server.routes,
        '/api/map-art',
        mockReq('POST', { pixels_per_unit: 2 }, '/api/map-art?name=FlipRace'),
      ),
    ])
    expect([r1.status, r2.status].sort()).toEqual([200, 409])

    const baked = PNG.sync.read(fs.readFileSync(path.join(flipDir, 'ground.png')))
    expect([baked.width, baked.height]).toEqual([8, 8])
    const rgbAt = (x: number, y: number) => {
      const i = (y * baked.width + x) * 4
      return [baked.data[i], baked.data[i + 1], baked.data[i + 2]]
    }
    // Unflipped tile at (0,0): top-left (0,0) is Red, top-right (2,0) is Green
    expect(rgbAt(0, 0)).toEqual([255, 0, 0])
    expect(rgbAt(2, 0)).toEqual([0, 255, 0])
    // H-flipped tile at (1,0) -> pixel x=4..7, y=0..3: top-left (4,0) is Green, top-right (6,0) is Red!
    expect(rgbAt(4, 0)).toEqual([0, 255, 0])
    expect(rgbAt(6, 0)).toEqual([255, 0, 0])
    // V-flipped tile at (0,1) -> pixel x=0..3, y=4..7: top-left (0,4) is Blue, bottom-left (0,6) is Red!
    expect(rgbAt(0, 4)).toEqual([0, 0, 255])
    expect(rgbAt(0, 6)).toEqual([255, 0, 0])
    // H+V-flipped tile at (1,1) -> pixel x=4..7, y=4..7: top-left (4,4) is Yellow, bottom-right (6,6) is Red!
    expect(rgbAt(4, 4)).toEqual([255, 255, 0])
    expect(rgbAt(6, 6)).toEqual([255, 0, 0])
    void f
  })
})
