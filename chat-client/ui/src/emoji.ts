import type { EmojiGroup, TeamEmoji } from './api'

/**
 * The usual ones, each with its names as they stand between colons, and other words that people look for it by. They are
 * here until the worker has said them all (every-emoji.ts), and come first after that.
 */
const SOURCE = `👍 +1,thumbsup,thumbs_up yes like ok|👎 -1,thumbsdown,thumbs_down no dislike|❤️ heart,red_heart love|😂 joy laugh tears|🎉 tada,party_popper celebrate|👀 eyes look looking|✅ white_check_mark done yes|🙏 pray,folded_hands thanks please|🔥 fire hot|🚀 rocket ship launch|💯 100,hundred_points perfect|👏 clap,clapping_hands applause|🙌 raised_hands,raising_hands praise|💪 muscle,flexed_biceps strong|🤝 handshake deal|👋 wave,waving_hand hello bye|✌️ v,victory_hand peace|🤞 crossed_fingers luck|👌 ok_hand fine|🤙 call_me_hand|👆 point_up_2|👇 point_down|👉 point_right|👈 point_left|✋ hand,raised_hand stop|🫡 saluting_face salute|🫶 heart_hands|🤷 shrug,person_shrugging dunno|🤦 facepalm|🙋 raising_hand raise question|😀 grinning,grinning_face grin happy|😃 smiley happy smile|😄 smile happy|😁 grin beaming|😅 sweat_smile phew|🤣 rofl rolling laugh|😊 blush smile|🙂 slightly_smiling_face slight smile|🙃 upside_down_face|😉 wink,winking_face|😍 heart_eyes love|🥰 smiling_face_with_three_hearts love|😘 kissing_heart kiss|😋 yum|😎 sunglasses cool|🤩 star_struck wow|🥳 partying_face party|🤔 thinking,thinking_face think hmm|🤨 raised_eyebrow|😐 neutral_face|😑 expressionless|😶 no_mouth silent|🙄 roll_eyes eye|😏 smirk,smirking_face|😬 grimacing,grimacing_face grimace|😌 relieved,relieved_face|😔 pensive,pensive_face sad|😪 sleepy,sleepy_face|😴 sleeping,sleeping_face sleep zzz|😷 mask sick|🤒 face_with_thermometer ill|🤕 face_with_head_bandage hurt|🤯 exploding_head mind blown|🥵 hot_face|🥶 cold_face|😵 dizzy_face|🥴 woozy_face|😕 confused,confused_face|😟 worried,worried_face|🙁 slightly_frowning_face frown|😮 open_mouth wow|😲 astonished,astonished_face|😳 flushed,flushed_face|🥺 pleading_face|😢 cry,crying_face sad|😭 sob crying|😱 scream|😤 triumph huff|😠 angry,angry_face|😡 rage,pout,enraged_face mad|🤬 cursing_face swear|💀 skull dead|💩 poop,pile_of_poo|🤡 clown_face|👻 ghost|👽 alien|🤖 robot bot agent|🎃 jack_o_lantern pumpkin|😺 smiley_cat,grinning_cat|🐶 dog,dog_face|🐱 cat,cat_face|🐻 bear|🦊 fox_face,fox|🐼 panda_face,panda|🐧 penguin|🐢 turtle slow|🐛 bug|🦋 butterfly|🐝 bee,honeybee|🦄 unicorn|🌱 seedling grow|🌵 cactus|🌴 palm_tree holiday vacation|🌸 cherry_blossom flower|🌹 rose|🌈 rainbow|☀️ sunny,sun|🌙 crescent_moon|⭐ star|✨ sparkles new|⚡ zap,high_voltage lightning fast|❄️ snowflake snow cold|🌊 ocean,water_wave|☕ coffee,hot_beverage|🍵 tea|🍺 beer,beer_mug|🍻 beers cheers|🥂 clinking_glasses toast cheers|🍷 wine_glass|🍕 pizza|🍔 hamburger burger|🌮 taco|🍎 apple,red_apple|🍌 banana|🥑 avocado|🍪 cookie|🎂 birthday,birthday_cake|🍿 popcorn|⚽ soccer,soccer_ball football|🏀 basketball|🎮 video_game|🎯 dart,bullseye target goal|🏆 trophy win|🥇 1st_place_medal gold first|🎁 gift,wrapped_gift present|🎵 musical_note music|🎸 guitar|🏠 house home|🏢 office,office_building|✈️ airplane plane travel|🚗 car,red_car,automobile|🚨 rotating_light,police_car_light alert siren urgent|🚧 construction wip|💡 bulb,light_bulb idea|💻 computer,laptop|🖥️ desktop_computer|📱 iphone,mobile_phone|⌨️ keyboard|🔋 battery|🔌 electric_plug|💾 floppy_disk save|📷 camera|🎥 movie_camera video|📞 telephone_receiver call|⏰ alarm_clock|⏳ hourglass_flowing_sand waiting|📅 date,calendar|📌 pushpin pin|📎 paperclip clip attach|📝 memo,pencil note|📚 books docs|📈 chart_with_upwards_trend,chart_increasing up growth|📉 chart_with_downwards_trend,chart_decreasing down|📊 bar_chart|📦 package release|✉️ envelope mail letter|🔒 lock,locked private|🔓 unlock,unlocked|🔑 key|🔨 hammer build|🔧 wrench fix|⚙️ gear settings|🧪 test_tube|🔍 mag search|🔗 link|💰 moneybag,money_bag|💸 money_with_wings spend|⚠️ warning|❌ x,cross_mark no wrong|❓ question|❗ exclamation|➕ heavy_plus_sign,plus|➖ heavy_minus_sign,minus|➡️ arrow_right,right_arrow|⬅️ arrow_left,left_arrow|⬆️ arrow_up,up_arrow|⬇️ arrow_down,down_arrow|🔁 repeat,repeat_button again|🆕 new,new_button|🆗 ok,ok_button|🟢 green_circle|🟡 yellow_circle|🔴 red_circle|🔵 large_blue_circle,blue_circle|⚫ black_circle|⚪ white_circle|💔 broken_heart|🧡 orange_heart|💛 yellow_heart|💚 green_heart|💙 blue_heart|💜 purple_heart|🖤 black_heart|🇧🇷 brazil,flag_brazil`

export interface Emoji {
  emoji: string
  /** As they stand between the colons, the usual one first. */
  names: readonly string[]
  /** What it is: "thumbs up". */
  label: string
  /** Other words that find it. */
  more: readonly string[]
  /** All the words that it is found by, apart. */
  words: readonly string[]
  /** Its place among the usual ones; the others come after them, as the worker lists them. */
  order: number
}

/** The emoji that this page knows, as a picker shows them. */
export interface Known {
  groups: readonly { name: string; emoji: readonly Emoji[] }[]
  all: readonly Emoji[]
}

/** Without accents, in small letters. */
const bare = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

const RARE = 10_000

function emojiOf(
  emoji: string,
  names: readonly string[],
  label: string,
  more: readonly string[],
  order: number,
): Emoji {
  const words = [...names.flatMap((name) => name.split('_')), ...bare(label).split(/[^a-z0-9]+/), ...more]
  return { emoji, names, label, more, words: [...new Set(words)].filter(Boolean), order }
}

const USUAL = SOURCE.split('|').map((entry, order) => {
  const [emoji, called, ...more] = entry.split(' ')
  const names = called.split(',')
  return emojiOf(emoji, names, names[names.length - 1].replace(/_/g, ' '), more, order)
})

/** The usual ones, until the others came. */
export const FEW: Known = { groups: [{ name: '', emoji: USUAL }], all: USUAL }
/** Two rows of a picker. */
const OFTEN = 16

/** All that the worker knows, with the other words of the usual ones. */
export function knowing(groups: readonly EmojiGroup[]): Known {
  const usual = new Map(USUAL.map((e) => [e.emoji, e]))
  let rare = RARE
  const known = groups.map(({ name, emoji }) => ({
    name,
    emoji: emoji.map(({ emoji, names, label }) => {
      const mine = usual.get(emoji)
      return emojiOf(emoji, names, label, mine?.more ?? [], mine?.order ?? rare++)
    }),
  }))
  const all = known.flatMap((group) => group.emoji)
  const often = all.filter((e) => e.order < OFTEN).sort((a, b) => a.order - b.order)
  return { groups: [{ name: OFTEN_USED, emoji: often }, ...known], all }
}

/** The group on top: what this person reaches for. */
export const OFTEN_USED = 'Often used'

/** The ones people reach for: first in the picker and in every message's menu. */
export const QUICK = ['👍', '❤️', '😂', '🎉', '👀', '✅']

/** What an emoji is, for who hears it: "thumbs up", and one of the team by its name. Others are read as they are. */
export const labelOf = (emoji: string, known: Known) =>
  known.all.find((e) => e.emoji === emoji)?.label ?? emoji.replace(/^:(.+):$/, '$1')

/** Where a word stands in the words of an emoji: 0 at the beginning of one, 1 within one, 2 nowhere. */
const place = (words: readonly string[], wanted: string) =>
  words.some((w) => w.startsWith(wanted)) ? 0 : words.some((w) => w.includes(wanted)) ? 1 : 2

/**
 * For a picker: those with every word of the query. First the one that is called so, then those where each word begins
 * one of theirs, then the rest; the usual ones before the others each time.
 */
export function findEmoji(query: string, known: Known = FEW): readonly Emoji[] {
  const written = bare(query).replace(/:/g, ' ').trim()
  const wanted = /^[+-]1$/.test(written) ? [written] : written.split(/[\s_-]+/).filter(Boolean)
  if (wanted.length === 0) return known.all
  const name = wanted.join('_')
  return known.all
    .flatMap((e) => {
      if (e.emoji === query.trim() || e.names.includes(name)) return [{ e, rank: -1 }]
      const places = wanted.map((word) => place(e.words, word))
      return places.includes(2) ? [] : [{ e, rank: Math.max(...places) }]
    })
    .sort((a, b) => a.rank - b.rank || a.e.order - b.e.order)
    .map(({ e }) => e)
}

/** How well a name that is being written fits: 0 is the name itself, then its beginning, then another word's. */
function fits(names: readonly string[], words: readonly string[], wanted: string): number {
  if (names.includes(wanted)) return 0
  if (names.some((name) => name.startsWith(wanted))) return 1
  return words.some((word) => word.startsWith(wanted)) ? 2 : 9
}

/** Emoji of the team and those that everybody has, for what was written after a `:`; the best first. */
export function completeEmoji(
  written: string,
  team: readonly TeamEmoji[],
  known: Known,
  most: number,
): ({ team: TeamEmoji; name: string } | { emoji: Emoji; name: string })[] {
  const wanted = /^[+-]/.test(written) ? written : bare(written).replace(/-/g, '_')
  // Every `:` in a sentence would open it. Of one letter only ❌ is offered: `x` is what people call it.
  if (wanted.length < 2 && wanted !== 'x') return []
  const alone = wanted.length < 2
  const own = team.map((e) => ({
    rank: fits([e.name], e.name.split(/[_-]/), wanted),
    order: -1,
    choice: { team: e, name: e.name },
  }))
  const others = known.all.map((e) => ({
    rank: fits(e.names, e.words, wanted),
    order: e.order,
    choice: { emoji: e, name: e.names.find((n) => n.startsWith(wanted)) ?? e.names[0] },
  }))
  return [...own, ...others]
    .filter(({ rank }) => (alone ? rank === 0 : rank < 9))
    .sort((a, b) => a.rank - b.rank || a.order - b.order)
    .slice(0, most)
    .map(({ choice }) => choice)
}

/** Those of the team with this in their name, first the ones that begin with it. */
export function findTeamEmoji(team: readonly TeamEmoji[], query: string): TeamEmoji[] {
  const wanted = bare(query).replace(/[:\s]+/g, '')
  const at = (e: TeamEmoji) => e.name.replace(/[_-]/g, '').indexOf(wanted.replace(/[_-]/g, ''))
  return team.filter((e) => at(e) >= 0).sort((a, b) => Number(at(a) > 0) - Number(at(b) > 0))
}

/** What was typed or pasted as a name: `Coração 2` is `coracao_2`. */
export const asEmojiName = (typed: string) => bare(typed).replace(/:/g, '').replace(/\s+/g, '_')

/** The name an emoji gets from its file: `Ship Day (1).png` is `ship_day_1`. */
export const emojiName = (file: string) =>
  bare(file.replace(/\.[a-z0-9]+$/i, ''))
    .replace(/[^a-z0-9_-]+/g, '_')
    .replace(/^_+|_+$/g, '')
    .slice(0, 32)

/** The emoji that everybody has under a name, as the worker reads `:name:`. */
export function emojiNamed(name: string, known: Known = FEW): string | undefined {
  const written = name.toLowerCase()
  // As Slack writes some of them: `man-shrugging`.
  const wanted = [written, written.replace(/-/g, '_')]
  return known.all.find((e) => e.names.some((n) => wanted.includes(n)))?.emoji
}

/** The names in a text as the emoji they mean. Those of the team stay as they are written. */
export const withEmoji = (text: string, team: readonly TeamEmoji[], known: Known = FEW) =>
  text.replace(/(?<=^|[\s(]):([\p{L}\p{N}_+-]+):/gu, (written, name) =>
    team.some((e) => e.name === name) ? written : (emojiNamed(name, known) ?? written),
  )
