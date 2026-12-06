const { playGame } = require('./player.js')
const { openRunner } = require('./runtime.js')
const settings = require('./settings.js')

const app = wx.getAppBaseInfo ? wx.getAppBaseInfo() : wx.getSystemInfoSync()
const language = settings.language || (/^zh/i.test(app.language) ? 'zh' : 'en')
function load() {
  return new Promise((resolve, reject) => {
    wx.loadSubpackage({ name: 'content', success: resolve, fail: reject })
  }).then(() => openRunner(language, settings.saveKey))
}
playGame(wx, language, load, (title, content) => wx.showModal({ title, content, showCancel: false }))
