export type Rect = [number, number, number, number]
export type Pose = 'flat' | 'book' | 'tabletop' | 'trifold'
export interface RegionLayout {
  width: number
  height: number
  scene: Rect
  controls: Rect
  details: Rect
  tabletop: boolean
  ui_scale: number
  density: number
}
export interface Finding {
  kind: string
  id: string
  other?: string
}
export interface Snapshot {
  widgets: { id: string, bounds: Rect, interactive: boolean }[]
  issues: Finding[]
}
export interface Hit {
  id: string
  bounds: Rect
}
interface Device {
  width: number
  height: number
  insets: Rect // top, right, bottom, left
  camera: Rect
  harmony?: boolean
  poses: Pose[]
}
// Editable test geometries in logical units. They do not identify actual
// hardware or depend on a vendor reporting a particular product name.
export const devices = {
  phone: { width:393, height:852, insets:[54,0,34,0], camera:[137,10,119,34], poses:['flat'] },
  tablet: { width:1194, height:834, insets:[24,0,20,0], camera:[588,6,16,16], poses:['flat'] },
  fold: { width:830, height:720, insets:[44,13,16,57], camera:[395,1,39,39], poses:['flat','book','tabletop'] },
  harmony: { width:800, height:750, insets:[28,8,18,8], camera:[386,4,22,22], harmony:true, poses:['flat','book','tabletop'] },
  flip: { width:412, height:900, insets:[35,0,24,0], camera:[193,4,26,26], poses:['flat','tabletop'] },
  triple: { width:1160, height:760, insets:[36,0,24,0], camera:[172,6,24,24], harmony:true, poses:['flat','book','tabletop','trifold'] },
} satisfies Record<string, Device>
export type Profile = keyof typeof devices
export const profileNames = Object.keys(devices) as Profile[]

export function metrics(name: Profile, rotated: boolean, pose: Pose, position: number,
                        uiScale: number, inset: number, density: number) {
  const d: Device = devices[name]
  const [w,h] = rotated ? [d.height,d.width] : [d.width,d.height]
  const [top,right,bottom,left] = d.insets
  const [t,r,b,l] = rotated ? [right,bottom,left,top] : d.insets
  const [x,y,cw,ch] = d.camera
  const camera: Rect = rotated ? [y,d.width-x-cw,ch,cw] : d.camera
  const safe = { left:l+inset, top:t+inset, width:w-l-r-inset*2, height:h-t-b-inset*2 }
  const reserved: Rect[] = [[0,0,w,safe.top],[0,h-b-inset,w,b+inset],
    [0,safe.top,safe.left,safe.height],[w-r-inset,safe.top,r+inset,safe.height]]
  const hinges: Rect[] = []
  if (pose === 'tabletop') hinges.push([0,Math.round(h*position)-4,w,8])
  if (pose === 'book') hinges.push([Math.round(w*position)-5,0,10,h])
  if (pose === 'trifold') hinges.push([Math.round(w/3)-5,0,10,h],[Math.round(w*2/3)-5,0,10,h])
  // Measure the actual expanded gap below from the engine's regions.
  return { width:w,height:h,safe,reserved,camera,hinges,folds:hinges.flat(),
    harmony:d.harmony ?? false,uiScale,density }
}

export function blockedBands(layout: RegionLayout): Rect[] {
  const panes = [layout.scene, layout.controls, layout.details].filter(r => r[2] && r[3])
  const axis = layout.tabletop ? 1 : 0
  panes.sort((a,b) => a[axis] - b[axis])
  return panes.slice(1).flatMap((b,i): Rect[] => {
    const a=panes[i]
    const edge=a[axis]+a[axis+2]
    const gap=b[axis]-edge
    if (gap<0.5) return []
    return axis ? [[0,edge,layout.width,gap]] : [[edge,0,gap,layout.height]]
  })
}

function intersects(a: Rect,b: Rect) {
  return Math.min(a[0]+a[2],b[0]+b[2])-Math.max(a[0],b[0])>0.5 &&
    Math.min(a[1]+a[3],b[1]+b[3])-Math.max(a[1],b[1])>0.5
}

export function diagnose(hits:Hit[], blocked:Rect[], viewport:RegionLayout) {
  const issues:Finding[]=[]
  hits.forEach(({id,bounds},i) => {
    const [x,y,w,h]=bounds
    if (x<-.5 || y<-.5 || x+w>viewport.width+.5 || y+h>viewport.height+.5) issues.push({kind:'overflow',id})
    if (blocked.some(b=>intersects(bounds,b))) issues.push({kind:'occluded',id})
    if (w<43.5 || h<43.5) issues.push({kind:'small_target',id})
    for (let j=0;j<i;j++) if (intersects(hits[j].bounds,bounds)) {
      issues.push({kind:'overlap',id,other:hits[j].id})
    }
  })
  return issues
}
