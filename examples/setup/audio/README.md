# セットアップの効果音

Freesound の各作品ページにある高音質プレビューから、以下の [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/) 素材を使用しています。再生時の外部通信はありません。

| ファイル | 使用した作品 | 編集内容 |
| --- | --- | --- |
| flight.ogg | [Ethereal Woosh.wav / newagesoup](https://freesound.org/people/newagesoup/sounds/462089/)、[Ambient F Sharp Minor Ethereal Choir Pad 1 / deadrobotmusic](https://freesound.org/people/deadrobotmusic/sounds/808032/)、[Synth up / Rvgerxini](https://freesound.org/people/Rvgerxini/sounds/547113/) | 飛行に合わせて合唱の抜粋を3つの音域に重ね、低音と風の音を加えたステレオミックス |
| glow.ogg | [Ambient F Sharp Minor Ethereal Choir Pad 1 / deadrobotmusic](https://freesound.org/people/deadrobotmusic/sounds/808032/) | 合唱を短く切り出し、音量と余韻を調整 |
| touch.ogg、touch-b.ogg、touch-c.ogg | 上記の flight と glow | 風の立ち上がりと合唱の低域に、柔らかな打音とガラスの倍音を重ねた3種類。短いステレオ残響を追加 |

本体には `prepare-assets.cjs` で変換した 24 kHz の PCM WAV を `src/browser/internal/setup/` に同梱しています。
