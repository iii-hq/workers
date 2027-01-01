/** Some of what `emoji::all` answers, as it answers it. */
import type { EmojiGroup } from '../src/api'

export const SOME: EmojiGroup[] = [
  {
    name: 'Smileys',
    emoji: [
      { emoji: '😃', label: 'grinning face with big eyes', names: ['smiley', 'grinning_face_with_big_eyes'] },
      { emoji: '😄', label: 'grinning face with smiling eyes', names: ['smile', 'grinning_face_with_smiling_eyes'] },
      { emoji: '😍', label: 'smiling face with heart-eyes', names: ['heart_eyes', 'smiling_face_with_heart_eyes'] },
      { emoji: '🤔', label: 'thinking face', names: ['thinking', 'thinking_face'] },
      { emoji: '😻', label: 'smiling cat with heart-eyes', names: ['heart_eyes_cat', 'smiling_cat_with_heart_eyes'] },
      { emoji: '❤️', label: 'red heart', names: ['heart', 'red_heart'] },
      { emoji: '💯', label: 'hundred points', names: ['100', 'hundred_points'] },
    ],
  },
  {
    name: 'People',
    emoji: [
      {
        emoji: '🖐️',
        label: 'hand with fingers splayed',
        names: ['raised_hand_with_fingers_splayed', 'hand_with_fingers_splayed'],
      },
      { emoji: '✋', label: 'raised hand', names: ['hand', 'raised_hand'] },
      { emoji: '👌', label: 'OK hand', names: ['ok_hand'] },
      { emoji: '👍', label: 'thumbs up', names: ['+1', 'thumbsup', 'thumbs_up'] },
      { emoji: '👎', label: 'thumbs down', names: ['-1', 'thumbsdown', 'thumbs_down'] },
      { emoji: '🙌', label: 'raising hands', names: ['raised_hands', 'raising_hands'] },
      { emoji: '🤷', label: 'person shrugging', names: ['shrug', 'person_shrugging'] },
      { emoji: '🤷‍♂️', label: 'man shrugging', names: ['man_shrugging'] },
      {
        emoji: '🕴️',
        label: 'person in suit levitating',
        names: ['business_suit_levitating', 'person_in_suit_levitating'],
      },
    ],
  },
  {
    name: 'Nature',
    emoji: [
      { emoji: '🐑', label: 'ewe', names: ['sheep', 'ewe'] },
      { emoji: '🦈', label: 'shark', names: ['shark'] },
      { emoji: '🐚', label: 'spiral shell', names: ['shell', 'spiral_shell'] },
    ],
  },
  {
    name: 'Travel',
    emoji: [
      { emoji: '🚌', label: 'bus', names: ['bus'] },
      { emoji: '🚎', label: 'trolleybus', names: ['trolleybus'] },
      { emoji: '🚗', label: 'automobile', names: ['car', 'red_car', 'automobile'] },
      { emoji: '🚙', label: 'sport utility vehicle', names: ['blue_car', 'sport_utility_vehicle'] },
      { emoji: '🚏', label: 'bus stop', names: ['busstop', 'bus_stop'] },
      { emoji: '🛳️', label: 'passenger ship', names: ['passenger_ship'] },
      { emoji: '🚢', label: 'ship', names: ['ship'] },
      { emoji: '🚀', label: 'rocket', names: ['rocket'] },
      { emoji: '🔥', label: 'fire', names: ['fire'] },
    ],
  },
  {
    name: 'Activities',
    emoji: [
      { emoji: '🎉', label: 'party popper', names: ['tada', 'party_popper'] },
      { emoji: '🎯', label: 'bullseye', names: ['dart', 'bullseye'] },
    ],
  },
  {
    name: 'Objects',
    emoji: [
      { emoji: '🎧', label: 'headphone', names: ['headphones', 'headphone'] },
      { emoji: '🧯', label: 'fire extinguisher', names: ['fire_extinguisher'] },
    ],
  },
  {
    name: 'Symbols',
    emoji: [
      { emoji: '✅', label: 'check mark button', names: ['white_check_mark', 'check_mark_button'] },
      { emoji: '❌', label: 'cross mark', names: ['x', 'cross_mark'] },
    ],
  },
]
