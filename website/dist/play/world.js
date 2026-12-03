export const avatars = {
  traveler: { name: "旅人", en: "Traveler" },
  sage: { name: "药师", en: "Herbalist" },
  scout: { name: "斥候", en: "Scout" },
};
export const tracks = { footpath: "小路晨光", lamplight: "窗边灯火", brook: "溪上来风" };
export const maps = {
  Moonvale: { name: "村口", file: "map", patch: [9, 10, 8, 4], brushes: [1, 4, 104] },
  Cottage: { name: "小屋", file: "cottage", patch: [7, 8, 7, 3], brushes: [105, 126] },
  Shop: { name: "商店", file: "shop", patch: [7, 8, 7, 3], brushes: [126, 105] },
};
export const brushes = { 1: "青草", 4: "泥路", 104: "草丛", 105: "砖地", 126: "暖色地板" };
export const doors = { west: [6, 7], east: [18, 6] };
export const luna = [13, 9];
export const trainer = [15, 10];
export function otherRoom(room) { return room === "Cottage" ? "Shop" : "Cottage"; }

const storageKey = "dotzuki:moonvale:world:1";

export function loadWorld() {
  let saved;
  try { saved = JSON.parse(localStorage.getItem(storageKey)); } catch {}
  const world = {
    avatar: Object.hasOwn(avatars, saved?.avatar) ? saved.avatar : "traveler",
    music: Object.hasOwn(tracks, saved?.music) ? saved.music : "footpath",
    muted: saved?.muted !== false,
    west: saved?.west === "Shop" ? "Shop" : "Cottage",
    tiles: { Moonvale: {}, Cottage: {}, Shop: {} },
  };
  for (const [id, map] of Object.entries(maps)) {
    const [left, top, width, height] = map.patch;
    for (let y = top; y < top + height; y++) {
      for (let x = left; x < left + width; x++) {
        const gid = saved?.tiles?.[id]?.[[x, y]];
        if (map.brushes.includes(gid)) world.tiles[id][[x, y]] = gid;
      }
    }
  }
  return world;
}

export function saveWorld(world) {
  try { localStorage.setItem(storageKey, JSON.stringify(world)); return true; }
  catch { return false; }
}

let mapData;
export function loadMaps() {
  mapData ??= Promise.all(Object.entries(maps).map(async ([id, map]) => {
    const url = new URL("./moonvale/" + map.file + ".tmx.json", import.meta.url);
    const response = await fetch(url);
    if (!response.ok) throw new Error(map.name + "地图载入失败");
    return [id, await response.json()];
  })).then(Object.fromEntries).catch(error => { mapData = undefined; throw error; });
  return mapData;
}

export function paintedMap(base, id, world) {
  const map = structuredClone(base);
  const ground = map.layers.find(layer => layer.name === "ground");
  for (const [key, gid] of Object.entries(world.tiles[id])) {
    const [x, y] = key.split(",").map(Number);
    ground.data[y * map.width + x] = gid;
  }
  if (id === "Moonvale") {
    const collision = map.layers.find(layer => layer.name === "collision");
    for (const [x, y] of Object.values(doors)) collision.data[y * map.width + x] = 0;
  }
  return map;
}

export function roomObjects(world) {
  const village = {
    npcs: [
      { id: 1, name: "Luna", x: luna[0], y: luna[1], facing: "down", sprite: "overworld/npcs/luna.png", talk: "village_paths" },
      { id: 2, name: "Mossling", x: trainer[0], y: trainer[1], facing: "down", sprite: "overworld/npcs/mossling.png", talk: "moss_sparring" },
    ],
    warps: [],
  };
  const rooms = { Moonvale: village };
  for (const [side, [x, y]] of Object.entries(doors)) {
    const room = side === "west" ? world.west : otherRoom(world.west);
    village.warps.push({ x, y, dest_map: room, dest_x: 10, dest_y: 11 });
    rooms[room] = { warps: [{ x: 10, y: 12, dest_map: "Moonvale", dest_x: x, dest_y: y + 1 }] };
  }
  return rooms;
}
