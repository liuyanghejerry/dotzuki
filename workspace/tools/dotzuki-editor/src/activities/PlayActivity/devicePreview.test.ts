import { describe, expect, it } from 'vitest'
import { blockedBands, devices, diagnose, metrics, profileNames, type RegionLayout } from './devicePreview'

describe('device preview geometry', () => {
  it('rotates sensors and insets in the same logical coordinates for every preset', () => {
    for (const profile of profileNames) {
      for (const pose of devices[profile].poses) {
        for (const rotate of [true, false]) {
          const m = metrics(profile, rotate, pose, .45, 1.5, 6, 3)
          const { left, top, width, height } = m.safe
          const [x,y,w,h] = m.camera
          expect(x + w <= left || y + h <= top || x >= left + width || y >= top + height).toBe(true)
          expect(m.folds).toHaveLength(pose === 'trifold' ? 8 : pose === 'flat' ? 0 : 4)
          expect(m.width).toBe(rotate ? devices[profile].height : devices[profile].width)
          expect(m.density).toBe(3)
          expect(m.uiScale).toBe(1.5)
        }
      }
    }
  })

  it('reports the full excluded band and ignores targets on its boundary', () => {
    const v: RegionLayout = { width:800,height:720,scene:[0,0,800,312],controls:[0,388,800,332],
      details:[0,0,0,0],tabletop:true,density:2,ui_scale:1 }
    expect(blockedBands(v)).toEqual([[0,312,800,76]])
    expect(diagnose([{id:'ok',bounds:[0,388,44,44]}],blockedBands(v),v)).toEqual([])
    expect(diagnose([
      {id:'ok',bounds:[0,388,44,44]},
      {id:'bad',bounds:[-1,372,31,44]},
    ],blockedBands(v),v).map(x=>x.kind)).toEqual(['overflow','occluded','small_target','overlap'])
  })

  it('sorts mirrored panes before measuring both creases', () => {
    expect(blockedBands({width:930,height:680,scene:[320,0,300,680],controls:[0,0,300,680],
      details:[630,0,300,680],tabletop:false,density:2,ui_scale:1}))
      .toEqual([[300,0,20,680],[620,0,10,680]])
  })
})
