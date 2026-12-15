# Variable Guitar

弦・ピック・ピックアップを、実物の値から物理的にありえない値まで連続的に変えられるエレキギター音源（モーダル合成、nih-plug）。
設計は [docs/DESIGN.md](docs/DESIGN.md)、実際の DI 録音との比較は [docs/comparison](docs/comparison/README.md)。

## 今できること（DESIGN §10 の 1〜6 と 7 の一部）

- 6 本の弦のモーダル合成（2 偏波、最大 256 モード）。ゲージ・密度・ヤング率から張力と剛性を求め、音高は保つ
- 張力変調（強く弾いた直後に音程が少し高く、減衰とともに落ちる。Tension Mod で 0〜4 倍）
- ピックとの接触（弦を押して縁を滑って離れる。弾く位置・接触幅・剛性・角度）。鳴っている弦を弾き直すと、当たるときの振動の位相で音が変わる
- 磁気ピックアップのコムフィルタ（位置・開口・コイル間隔、ブリッジ / ネックの混合）とコイルの RLC
- 運指（手の位置を持って弦とフレットを選ぶ、Let Ring）と、3 音以上の和音はコードフォームの辞書
  （オープンコード、バレー、パワーコード、弦セットごとのトライアドとセブンス）から最も近いものを選ぶ。Shape Fidelity でフォームを丸ごと鳴らす
- ストロークの振り子: ホストの拍の位置で表拍はダウン（低い弦から）、裏拍はアップ（高い弦から、少し弱く、ピックの角度が逆）。
  エコノミーピッキング、MIDI チャンネル = 弦番号の指定
- ミュートの指（弦に触れた点の抵抗とばねを陰的に解く）: ストロークの途中の使わない弦はミュート弦、
  弱いノート（Dead Note Threshold 以下）はデッドノート。Palm Mute（ノブか CC 20）で手のひらを駒の近くに乗せる
- Auto Palm Mute: 6〜4 弦の単音・パワーコードを同じリズムで短く刻んでいたら、手のひらを少しずつ乗せる（4 つ目から）。
  強いアクセントや、次の刻みを過ぎて伸ばした音では離れる。長めに弾いた刻みには乗らない。CC 20 を送れば自動では乗らない
- 弦を止める（Release Touch）: ノートオフで押さえていた指を緩め、弦はフレットから離れて開放の長さに戻り、指は同じ位置に触れたまま止める。
  たわんでいた弦が浮き上がる小さな音が出る（減衰した音を離すと聞こえ、刻みでは和音に隠れる）。開放弦は手の位置の指を乗せて止める。
  短く切った和音は −40 dB まで 55 → 25〜30 ms で止まる。0 で触れずに Release の速さで減衰させるだけ（これまでと同じ）
- Strum Sloppiness（既定 0.3）: 2 本以上のストロークで、和音のすぐ外の弦にときどきピックが引っかかる（左手が触れていてミュート弦になる）。
  コードを替えるとき、前の和音を離してからすぐ次の和音が来ると、まだ指が着いていない弦は開放のまま弾かれ、
  指が触れて、着いたらハンマリングで押さえた音程になる（手の移動が大きいほど遅れる）。0 でこれまでと同じ
- ゴーストストローク: ホストが再生しているとき、3 音以上の和音を離したあと 1 拍以内の振り子の格子に次の音が来なければ、
  Ghost Strokes の確率でその和音の弦を左手で触れたまま弾く（チャカ。アップは高い 4 弦だけ）。押さえたままなら空振り
- レガート（Auto Legato）: 単音に重ねて次の単音が来たら、同じ弦で ±4 半音以内はハンマリング / プリング、
  ±12 半音以内（押弦どうし）はスライド（フレットごとに段になって動く。Slide Time）。重ねなければ今までどおりピッキング
- ビブラート: 押さえた弦の張力を上げ下げして、音程を上にだけ揺らす（手は 1 つなので押さえた弦すべてで同じ位相）。
  長く伸ばした単音・2 音には Auto Vibrato が 0.35 s 遅れてかかり、Mod Wheel（CC 1）なら和音にもすぐかかる。開放弦は揺れない。
  Vibrato Depth（深さ 1 での上がり幅）・Vibrato Rate、Humanize で速さが漂い深さが 1 音ごとに少し違う
- 先読み（Humanize Lookahead、0〜30 ms。既定 0）: その分音を遅らせてホストに報告し、先のイベントを見て弾く。
  ストロークのタイミングの揺らぎが遅れる向きだけから拍をはさむようになり、キーボードでばらけて届いた和音（30 ms まで）をひとつのコードフォームにまとめ、
  ゴーストストロークを格子の時刻に遅れずに入れる。0 ならこれまでとビット単位で同じ
- ピックは指板と平行に動き、傾いた面（Pick Angle、既定 20°）の分だけボディ側へ押す。アップは垂直・水平とも逆向きに押す
- ピッチベンド
- フレットとサドルの接触（§3）: 押さえたフレットより駒側のフレットに弦が当たってビリつく（Action・Neck Relief）。
  既定の弦高では、押さえた低音弦をいちばん強く弾いたときにわずかに当たる程度。Saddle Radius を大きくするとサドルの上でビリつき（ジャワリ）、
  Saddle Hardness が低いほど暗い。接触はエネルギーを保つ離散化で解くので、どれだけ硬く・低くしても発散しない。
  押さえると弦が伸びて少しシャープになり、Intonation（既定 100 %）で 12 フレットが合うよう駒の位置を補正する
- 駒（ボディ 16 モード）とネック（8 モード）を通した弦どうし・偏波どうしの結合（陰的に解く）。フレットごとのデッドスポット
- 内蔵アンプ（§13）: 12AX7 の段（Koren のモデル）× 1〜6、Fender ↔ Marshall のトーンスタック、プッシュプルとサグ、
  グリッド電流のブロッキングとカソードのパスコン、コーンの円板モードとセンターキャップ、
  密閉 ↔ 開放の箱、マイクの位置と距離、部屋の初期反射（ここからステレオ）。`Amp` を切れば DI のまま出る
- エフェクト（§14）: Compressor、Overdrive（Tube Screamer 型）、Chorus、Delay（テンポ同期）、Reverb（Spring ほか 6 種）
- 画面（§15）: 最後に弾いた音の倍音系列、実際の比で描いた指板（押さえているフレット・止めている弦・鳴っている弦、
  ピックとピックアップと手のひらの位置）、3 つのタブに分けた全部のノブ

## 使い方

```powershell
# WAV に書き出す（パラメータは Patch のフィールド名で上書きできる）
cargo run --release --example render -- renders/demo.wav demo
cargo run --release --example render -- renders/neck.wav demo pickup_mix=1
cargo run --release --example render -- renders/lead.wav demo od=1 od_drive=0.3 od_level=2 drive=0.7 stack_type=1 master=0.6
cargo run --release --example render -- renders/di.wav demo amp=0
cargo run --release --example render -- renders/fx.wav demo od=1 delay=1 delay_sync=3 reverb=1   # エフェクト
cargo run --release --example render -- renders/a2.wav note 45 0.8 6
cargo run --release --example render -- renders/fret7.wav note 52 0.8 6 string=5   # 弦を指定
cargo run --release --example render -- renders/full.wav demo shape_fidelity=1   # 3 音のコードもフォームを丸ごと鳴らす
cargo run --release --example render -- renders/palm.wav note 40 0.8 3 palm_mute=0.5   # パームミュート
cargo run --release --example render -- renders/rock.wav rock drive=0.6 stack_type=1   # パワーコードとミュートのリフ
cargo run --release --example render -- renders/chug.wav chug   # CC なしの低音の刻み（Auto Palm Mute が乗る / 離れる）
cargo run --release --example render -- renders/repeat.wav repeat string=5   # 同じ音の連打
cargo run --release --example render -- renders/legato.wav legato   # ハンマリング・プリング・スライド（ピッキングと交互）
cargo run --release --example render -- renders/strum.wav strum ghost_strokes=1   # 8 分のパターン（前半は短く切ってゴーストストローク、後半は伸ばす）
cargo run --release --example render -- renders/rush.wav demo lookahead=0.01   # 先読み 10 ms（頭を切って遅延を補償する）
cargo run --release --example render -- renders/vibrato.wav vibrato   # 長い音の Auto Vibrato、開放弦、Mod Wheel で揺らす和音
cargo run --release --example render -- renders/buzz.wav rock action=0.0003 neck_relief=0   # 弦高 0.3 mm でビリつくリフ
cargo run --release --example render -- renders/jawari.wav note 45 0.8 4 saddle_radius=1   # 平らなサドル（ジャワリ）

# プラグイン（target/bundled に CLAP / VST3）
cargo xtask bundle variable_guitar --release

# スタンドアロン（画面の指板か PC のキーボード、MIDI キーボードで弾く）
cargo run --release --bin variable_guitar_standalone
cargo run --release --bin variable_guitar_standalone -- --midi-input <デバイス名>
```

画面の操作:

- 指板を押すと、その弦のそのフレットが鳴る。押したまま同じ弦の上を動かすとハンマリングやスライド、弦をまたぐと次の弦を弾く
- 指板の下の `NECK` `BRIDGE` `PICK` `PALM` を横に動かすと、ピックアップ・弾く位置・手のひらの位置が変わる
- 倍音系列の部分音にマウスを乗せると、周波数と T60 が出て、指板の弦にそのモードの形が重なる
- ノブは上下にドラッグ（Shift で細かく）、ホイール、ダブルクリックで既定値
- PC のキーボード: 画面をクリックしてから `Z` … `M` と `Q` … `P` の 2 段。`←` `→` でオクターブ、`↓` `↑` でベロシティ（指板を押したときの強さにもなる）
