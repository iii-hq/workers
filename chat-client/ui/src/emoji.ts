/** The emoji of the picker, with the words that find them. */
const SOURCE = `👍 thumbsup yes like ok thumbs up +1|👎 thumbsdown no dislike thumbs down -1|❤️ heart love|😂 laugh joy tears|🎉 party tada celebrate|👀 eyes look looking|✅ done check yes|🙏 thanks please pray|🔥 fire hot|🚀 ship rocket launch|💯 hundred perfect|👏 clap applause|🙌 hands praise|💪 strong muscle|🤝 deal handshake|👋 wave hello bye|✌️ peace victory|🤞 fingers crossed luck|👌 ok fine|🤙 call me|👆 up point|👇 down point|👉 right point|👈 left point|✋ stop hand|🫡 salute|🫶 heart hands|🤷 shrug dunno|🤦 facepalm|🙋 raise hand question|😀 grin happy|😃 happy smile|😄 smile happy|😁 beaming|😅 sweat phew|🤣 rolling laugh|😊 blush smile|🙂 slight smile|🙃 upside down|😉 wink|😍 heart eyes love|🥰 love hearts|😘 kiss|😋 yum|😎 cool sunglasses|🤩 star struck wow|🥳 party face|🤔 think hmm|🤨 raised eyebrow|😐 neutral|😑 expressionless|😶 no mouth silent|🙄 eye roll|😏 smirk|😬 grimace|😌 relieved|😔 sad pensive|😪 sleepy|😴 sleep zzz|😷 mask sick|🤒 ill thermometer|🤕 hurt|🤯 mind blown|🥵 hot|🥶 cold|😵 dizzy|🥴 woozy|😕 confused|😟 worried|🙁 frown|😮 wow open mouth|😲 astonished|😳 flushed|🥺 pleading|😢 cry sad|😭 sob crying|😱 scream|😤 huff|😠 angry|😡 rage mad|🤬 swear|💀 dead skull|💩 poop|🤡 clown|👻 ghost|👽 alien|🤖 robot bot agent|🎃 pumpkin|😺 cat|🐶 dog|🐱 cat face|🐻 bear|🦊 fox|🐼 panda|🐧 penguin|🐢 turtle slow|🐛 bug|🦋 butterfly|🐝 bee|🦄 unicorn|🌱 seedling grow|🌵 cactus|🌸 blossom flower|🌹 rose|🌈 rainbow|☀️ sun|🌙 moon|⭐ star|✨ sparkles new|⚡ zap lightning fast|❄️ snow cold|🌊 wave water|☕ coffee|🍵 tea|🍺 beer|🍻 cheers beers|🥂 toast cheers|🍷 wine|🍕 pizza|🍔 burger|🌮 taco|🍎 apple|🍌 banana|🥑 avocado|🍪 cookie|🎂 cake birthday|🍿 popcorn|⚽ football soccer|🏀 basketball|🎮 game|🎯 target goal|🏆 trophy win|🥇 gold first|🎁 gift present|🎵 music|🎸 guitar|🏠 home house|🏢 office|✈️ plane travel|🚗 car|🚨 alert siren urgent|🚧 construction wip|💡 idea bulb|💻 laptop computer|🖥️ desktop|📱 phone|⌨️ keyboard|🔋 battery|🔌 plug|💾 save disk|📷 camera|🎥 video|📞 call telephone|⏰ alarm clock|⏳ hourglass waiting|📅 calendar date|📌 pin|📎 clip attach|📝 memo note|📚 books docs|📈 up chart growth|📉 down chart|📊 bar chart|📦 package release|✉️ mail letter|🔒 lock private|🔓 unlock|🔑 key|🔨 hammer build|🔧 wrench fix|⚙️ gear settings|🧪 test tube|🔍 search|🔗 link|💰 money|💸 spend money|⚠️ warning|❌ no wrong cross|❓ question|❗ exclamation|➕ plus|➖ minus|➡️ right arrow|⬅️ left arrow|⬆️ up arrow|⬇️ down arrow|🔁 repeat again|🆕 new|🆗 ok|🟢 green|🟡 yellow|🔴 red|🔵 blue|⚫ black|⚪ white|💔 broken heart|🧡 orange heart|💛 yellow heart|💚 green heart|💙 blue heart|💜 purple heart|🖤 black heart|🇧🇷 brazil`

export const EMOJI = SOURCE.split('|').map((entry) => {
  const space = entry.indexOf(' ')
  return { emoji: entry.slice(0, space), words: entry.slice(space + 1) }
})

/** The ones people reach for: first in the picker and in every message's menu. */
export const QUICK = ['👍', '❤️', '😂', '🎉', '👀', '✅']

export function findEmoji(query: string) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return EMOJI
  return EMOJI.filter((e) => e.emoji === query || words.every((w) => e.words.includes(w)))
}

/** The emoji somebody means by `:name:`. */
export function emojiNamed(name: string): string | undefined {
  const wanted = name.toLowerCase().replace(/_/g, ' ').trim()
  const rank = (words: string) => {
    if (words === wanted) return 0
    if (words.startsWith(`${wanted} `)) return 1
    if (` ${words} `.includes(` ${wanted} `)) return 2
    return words.replace(/ /g, '').includes(wanted.replace(/ /g, '')) && wanted.length > 3 ? 3 : 9
  }
  const best = EMOJI.map((e) => ({ emoji: e.emoji, rank: rank(e.words) })).sort((a, b) => a.rank - b.rank)[0]
  return best && best.rank < 9 ? best.emoji : undefined
}
