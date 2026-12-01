const map = "data/maps/Moonvale";
const utf8 = new TextEncoder();

function base64(bytes) {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function textFile(text) {
  return base64(utf8.encode(text));
}

export function sceneSource(draft) {
  const line = (name) => "@t(" + JSON.stringify(draft.en[name]) + ", " + JSON.stringify(draft.zh[name]) + ")";
  return `game_scene Moonvale {
  @storyline("village_paths") {
    @trigger(map = "Moonvale", on_enter = true)
    @speaker("Luna") {
      ${line("opening")}
    }
    @choice {
      @option(${line("firstChoice")}) {
        @speaker("Luna") {
          ${line("firstReply")}
        }
      }
      @option(${line("secondChoice")}) {
        @speaker("Luna") {
          ${line("secondReply")}
        }
      }
    }
  }
}`;
}

async function getAsset(path) {
  const response = await fetch(new URL(path, import.meta.url));
  if (!response.ok) throw new Error("无法加载 " + path + "（HTTP " + response.status + "）");
  return new Uint8Array(await response.arrayBuffer());
}

async function loadEngine() {
  const [engine, bytes] = await Promise.all([import("./engine/dotzuki.js"), getAsset("./engine/dotzuki_bg.wasm.gz")]);
  // Some static hosts already decode the gzip response during transfer.
  let module = bytes;
  if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    module = new Response(stream, { headers: { "Content-Type": "application/wasm" } });
  }
  await engine.default({ module_or_path: module });
  return engine.WasmRunner;
}

async function loadProject() {
  const assets = [
    [map + "/map.tmx.json", "map.tmx.json"],
    [map + "/tileset.png", "tileset.png"],
    ["gfx/overworld/player/sheet.png", "traveler.png"],
  ];
  const entries = await Promise.all(assets.map(async ([path, name]) =>
    [path, base64(await getAsset("./moonvale/" + name))]));
  return {
    ...Object.fromEntries(entries),
    ".dotzuki-editor.json": textFile(JSON.stringify({
      name: "Moonvale", dataRoot: "data", gfxRoot: "gfx", game: { entryMap: "Moonvale" },
      activities: [
        { id: "maps", type: "map", config: { mapsDir: "maps" } },
        { id: "scripts", type: "script", config: { scriptsDir: "maps" } },
      ],
    })),
    [map + "/objects.json"]: textFile(JSON.stringify({
      npcs: [{ id: 1, name: "Luna", x: 13, y: 9, facing: "down", talk: "village_paths" }],
    })),
  };
}

let resources;
export async function playScene(source, language) {
  resources ??= Promise.all([loadEngine(), loadProject()]).catch((error) => {
    resources = undefined;
    throw error;
  });
  const [WasmRunner, files] = await resources;
  return new WasmRunner(JSON.stringify({ ...files, [map + "/script.scene"]: textFile(source) }), undefined, language);
}
