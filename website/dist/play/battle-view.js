const commands = { Fight: "战斗", Party: "队伍", Run: "撤退", Item: "道具" };
const lines = {
  "You won the battle!": "你赢得了切磋！", "You lost the battle…": "这场切磋结束了。",
  "Critical hit!": "击中要害！", "But it missed!": "这次没有命中。", "Got away safely!": "顺利撤退了。",
  "But there wasn't enough MP!": "魔力不足。", "It's super effective!": "效果拔群！",
};
export function battleLabel(text, lang) {
  if (!text || lang === "en") return text;
  return commands[text] ?? lines[text] ?? text
    .replace(/^(.+) used (.+)!$/, "$1使出了「$2」！")
    .replace(/^(\d+) damage!$/, "造成 $1 点伤害！")
    .replace(/^(.+) fainted!$/, "$1累得趴下了。")
    .replace(/^Go, (.+)!$/, "上吧，$1！");
}

export function battleView(field) {
  const ctx = field.querySelector("canvas").getContext("2d");
  const enemy = field.querySelector(".battle-enemy");
  const player = field.querySelector(".battle-player");
  const mp = player.querySelector(".battle-mp");
  const caption = field.querySelector(".battle-caption");
  const menu = field.querySelector(".battle-commands");
  const message = field.querySelector(".battle-message");
  const images = new Map();
  let shownAvatar;
  function sprite(path) {
    if (!images.has(path)) {
      const img = new Image();
      images.set(path, img);
      img.onload = drawArena;
      img.src = new URL("./moonvale/" + path + ".png", import.meta.url);
    }
    const img = images.get(path);
    return img.complete && img.naturalWidth ? img : null;
  }
  function drawArena() {
    if (!shownAvatar || !ctx) return;
    const c = ctx;
    c.imageSmoothingEnabled = false;
    const atlas = sprite("tileset");
    function tile(gid, x, y, size = 16) {
      if (atlas) c.drawImage(atlas, (gid - 1) % 16 * 16, Math.floor((gid - 1) / 16) * 16, 16, 16, x, y, size, size);
    }
    const rect = (x, y, w, h, color) => { c.fillStyle = color; c.fillRect(x, y, w, h); };
    rect(0, 0, c.canvas.width, c.canvas.height, "#b2be48");
    for (let x = 0; x < 20; x++) for (let y = 0; y < 11; y++) {
      tile((x * 7 + y * 23) % 11 === 0 ? 104 : 1, x * 16, y * 16);
    }
    for (const [x, y, gid] of [[0, 0, 75], [16, 0, 76], [32, 0, 77], [0, 16, 91], [16, 16, 92], [32, 16, 93],
      [277, 0, 72], [293, 0, 73], [309, 0, 74], [277, 16, 88], [293, 16, 89], [309, 16, 90],
      [15, 103, 102], [35, 101, 103], [288, 127, 103], [300, 128, 102], [188, 87, 104]]) tile(gid, x, y);
    function island(x, y, w) {
      rect(x + 6, y - 3, w - 12, 12, "#8c9b3c"); rect(x, y, w, 6, "#8c9b3c");
      rect(x + 7, y - 5, w - 14, 8, "#c8ce68"); rect(x + 2, y - 2, w - 4, 5, "#c8ce68");
    }
    island(177, 82, 102);
    island(16, 151, 110);
    const hero = sprite(shownAvatar);
    if (hero) c.drawImage(hero, 0, 32, 24, 32, 22, 66, 72, 96);
    const foe = sprite("mossling");
    if (foe) c.drawImage(foe, 0, 0, 24, 32, 192, -6, 72, 96);
  }

  function showStats(panel, actor) {
    panel.querySelector(".battle-name").textContent = actor.name;
    panel.querySelector(".battle-hp").textContent = actor.hp + "/" + actor.maxHp;
    const bar = panel.querySelector(".battle-bar span");
    bar.style.width = (actor.hp / actor.maxHp * 100) + "%";
    bar.classList.toggle("low-hp", actor.hp <= actor.maxHp / 3);
  }

  return (battle, avatar, lang) => {
    field.hidden = !battle;
    if (!battle) {
      shownAvatar = undefined;
      return;
    }
    if (avatar !== shownAvatar) {
      shownAvatar = avatar;
      drawArena();
    }
    field.lang = lang;
    showStats(enemy, battle.enemy);
    showStats(player, battle.player);
    mp.textContent = "MP " + battle.player.mp;

    const choosing = battle.choices.length > 0;
    caption.hidden = menu.hidden = !choosing;
    message.hidden = choosing;
    if (choosing) {
      caption.textContent = lang === "zh" ? "选择行动" : "Choose an action";
      const items = battle.choices.map((value, index) => {
        const item = document.createElement("li");
        item.textContent = battleLabel(value, lang);
        item.classList.toggle("selected", index === battle.selected);
        return item;
      });
      menu.replaceChildren(...items);
    } else {
      message.textContent = battleLabel(battle.text, lang) || "";
    }
  };
}
