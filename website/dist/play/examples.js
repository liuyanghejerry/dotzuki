// These stories ship with the page so playing and editing never needs model access.
export function storyExamples(villageChinese) {
  return {
    crossroads: {
      title: "村口的岔路",
      prompt: "让 Luna 在天黑前带路。给玩家一条能听见钟声的路，一条能看见萤火虫的路。",
      zh: villageChinese,
      en: {
        opening: "Where should we go before dark?",
        firstChoice: "Climb the tower",
        firstReply: "Listen! The bell is ringing at the top.",
        secondChoice: "Follow the river",
        secondReply: "Stay close. The fireflies are waking up.",
      },
    },
    letter: {
      title: "明天的来信",
      prompt: "村口的邮筒吐出一封来自明天的信。让玩家决定拆开它，还是给明天的自己回信。",
      zh: {
        opening: "邮戳是明天，信封上的字却是你的。要拆吗？",
        firstChoice: "拆开信封",
        firstReply: "只有一句话：「记得带伞。」你听，屋檐已经响了。",
        secondChoice: "给明天回信",
        secondReply: "你刚写下「你好吗」，邮筒里就传来两声轻轻的敲击。",
      },
      en: {
        opening: "Tomorrow's postmark, but that's your handwriting. Shall we open it?",
        firstChoice: "Open the letter",
        firstReply: "One line: “Take an umbrella.” Hear the rain on the roof?",
        secondChoice: "Write back to tomorrow",
        secondReply: "You write “How are you?” Two soft knocks come from inside the mailbox.",
      },
    },
    lantern: {
      title: "最后一盏河灯",
      prompt: "灯会散场后只剩一盏河灯。写两个结局，一个把光送出去，一个把人引回家。",
      zh: {
        opening: "大家都回家了。这最后一盏灯，要送给谁？",
        firstChoice: "把灯放进河里",
        firstReply: "看对岸！摆渡人举起了桨，他看见我们的灯了。",
        secondChoice: "把灯挂在村口",
        secondReply: "有脚步声。原来卖糖人的爷爷忘了带灯，正摸黑找路呢。",
      },
      en: {
        opening: "Everyone's gone home. Who gets the last lantern?",
        firstChoice: "Set it on the river",
        firstReply: "Look across the water! The ferryman lifts his oar. He sees our light.",
        secondChoice: "Hang it by the village gate",
        secondReply: "Footsteps! The old candy seller forgot his lamp. Now he can find his way home.",
      },
    },
  };
}
