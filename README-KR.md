<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/klang-header-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/klang-header-light.svg" />
  <img src="docs/images/klang-header-light.svg" alt="klang — Unity용 오픈소스 네이티브 Rust 오디오 미들웨어" width="100%" />
</picture>

<p>
  <a href="https://openupm.com/packages/com.kwanjoong.klang/"><img src="https://img.shields.io/npm/v/com.kwanjoong.klang?label=OpenUPM&registry_uri=https://package.openupm.com&style=flat-square&color=d9381e" alt="OpenUPM" /></a>
  <a href="https://github.com/kwan3854/Unity-Klang/releases"><img src="https://img.shields.io/github/v/release/kwan3854/Unity-Klang?include_prereleases&style=flat-square&color=18181b" alt="GitHub Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-52525b?style=flat-square" alt="MIT License" /></a>
  <a href="Packages/com.kwanjoong.klang/package.json"><img src="https://img.shields.io/badge/Unity-6%2B%20%7C%207%20CoreCLR%20Ready-18181b?style=flat-square" alt="Unity 6+ & 7 CoreCLR Ready" /></a>
</p>

<p>
  <a href="README.md">English</a> · <b>한국어</b> &nbsp;·&nbsp;
  <a href="#설치-openupm--upm">설치</a> ·
  <a href="#klang-studio--unity-에디터-내장-daw">Klang Studio</a> ·
  <a href="#벤치마크">벤치마크</a> ·
  <a href="#unity-6--unity-7-coreclr-대응">Unity 7 &amp; CoreCLR</a> ·
  <a href="docs/QUICKSTART.md">빠른 시작</a> ·
  <a href="docs/MIGRATING_FROM_FMOD_WWISE.md">FMOD / Wwise 이전</a>
</p>

---

## 왜 이름이 "Klang"인가요?

독일어로 ***Klang(클랑)***은 단순한 소음(*Geräusch*)이나 무미건조한 단음(*Ton*)이 아닙니다. 배음과 물체의 질감, 공간의 잔향까지 머금은 **'살아 있는 울림·음색'**을 뜻합니다.

그리고 영어로 소리 내 읽어보면 딱 ***clang!*** — 나무 망치로 법랑 냄비를 쳤을 때 울리는 그 경쾌한 **`깡!`** 소리이기도 하죠.

Klang은 온갖 물건이 서로 부딪히고, 긁히고, 튀고, 굴러다니는 물리 협동 게임을 만들다가 시작됐습니다. Unity 기본 오디오는 C# GC가 한 번 돌 때마다 뚝뚝 끊겼고, 정적인 WAV 샘플만으로는 물리 샌드박스의 생동감을 살릴 수 없었으며, 상용 미들웨어는 무거운 외부 툴·바이너리 `.bank` 충돌·매출 구간 라이선스를 강요했습니다.

그래서 "폴리 기능만 살짝 붙일까?" 대신 **게임 사운드 파이프라인 전체를 대체하는 네이티브 오디오 미들웨어**를 Rust로 처음부터 직접 만들었습니다. MIT 라이선스로, 누구나 제약 없이 쓸 수 있게요.

---

## 폴리 전용이 아닙니다 — 게임 사운드 시스템 전체를 담당합니다

일반 효과음, 3D 공간음향, 실시간 믹서, 인터랙티브 BGM, 근접 보이스 챗까지 **FMOD · Wwise가 맡던 게임 오디오 전체**를 커버하면서, 상용 미들웨어에도 기본 내장되지 않은 **실시간 물리 폴리 합성**을 무기처럼 얹었습니다.

| 영역 | 제공 기능 | 현재 상태 |
|---|---|---|
| **이벤트 &amp; 보이스 풀** | **512 논리 / 64~128 실보이스** 가상화·우선순위 스틸링, 안티앨리어싱 리샘플링, 64프레임 결정론적 렌더링, 자체 `readonly struct KlangResult<T>` 제로-할당 C# API | **v0.1.0 완료** (`v0.2.0`: Shuffle/Switch/Blend, 쿨다운, HDR 오디오) |
| **계층형 믹서 &amp; FX 랙** | 버스 트리, 센드/리턴, 사이드체인 더킹, 스냅샷 보간, RTPC 자동화, **내장 DSP 이펙트 10종** (파라메트릭 EQ, 컴프레서, FDN-8 리버브, 딜레이, 테이프 새츄레이터, 라디오, 8× 트루피크 리미터) | **v0.1.0 완료** |
| **인터랙티브 음악 엔진** | 샘플 단위 BPM/박/마디/마커 클록 (**1시간 재생 시 드리프트 `0` 샘플**), 멀티 스템 믹싱, 박/마디/마커 양자화 전환, 브릿지 구간, 스팅어 | **v0.1.0 완료** (`v0.2.0`: Opus / Vorbis / ADPCM 디스크 스트리밍) |
| **레이트레이싱 3D 공간음향** | 바이노럴 HRTF 패닝, 도플러, **Burst 61-레이 씬 스캐너 (`22.1 µs` p95)**, 실시간 차폐(Occlusion)·벽 투과, 초기 반사음 6탭, 공간 크기 자동 추정 리버브 | **v0.1.0 완료** (`v0.2.0`: Ambisonics 사운드필드 &amp; 룸 포탈 회절) |
| **물리 기반 프로시듀럴 폴리** | **16 × 16 재질 조합 모달 공명 매트릭스** × 6종 노면 상태(건조·젖음·자갈·잔디·눈·먼지), 연속 마찰/삐걱임, 유체·바람 합성, 포먼트 횡설수설(Gibberish) 보이스, IK 발소리 | **v0.1.0 완료** |
| **근접 보이스 챗 DSP** | 록프리 SPSC 모노 PCM 입력, 원음/무전기/깡통 이펙트(스퀠치 포함), 피치 텔레메트리 — 일반 사운드와 동일한 3D 공간음향 경로 통과 | **v0.1.0 완료** |
| **Klang Studio (에디터 내장 DAW)** | 외부 앱 없이 Unity 안에서 바로 여는 5탭 UI Toolkit DAW (`Window → Klang → Klang Studio`) + 3D 씬 뷰 음향 오버레이. Git Diff 가능한 `ScriptableObject` 원본 → `.klangbank` 베이크 | **v0.1.0 완료** (`v0.2.0`: 빌드 플레이어 원격 LiveLink 프로파일러) |

---

## 아키텍처

핵심 원칙은 단순합니다. **Unity의 관리 런타임(Mono / IL2CPP / CoreCLR)을 오디오 스레드에 절대 가까이 두지 않는 것.**  
C# 메인 스레드는 힙 할당 없는 값 타입 명령만 록프리 링 버퍼로 밀어 넣고, 실제 신호 처리는 C++ 네이티브 믹서 스레드 위의 **Rust SIMD 코어**가 전담합니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/arch-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/arch-light.svg" />
  <img src="docs/images/arch-light.svg" alt="Unity-Klang 풀스택 아키텍처" width="100%" />
</picture>

---

## Klang Studio — Unity 에디터 내장 DAW

사운드 하나 고치려고 FMOD Studio나 Wwise를 켜고, 다시 뱅크를 굽고, Unity로 돌아올 필요가 없습니다. `Window → Klang → Klang Studio` 한 번으로 이벤트 구성부터 재질 공명 조율, 버스 믹싱, 인터랙티브 BGM, 실시간 프로파일링, 3D 차폐 레이 시각화까지 전부 에디터 안에서 끝납니다.

<table>
  <tr>
    <td width="50%">
      <img src="docs/images/studio-events.png" alt="Klang Studio — 이벤트 에디터" width="100%" /><br />
      <b>1. 이벤트 그래프 &amp; 라이브 파라미터</b> — Blend·Random·Timeline 레이어, 레이어별 게인/피치/확률, 음량 보정 A/B 비교 청음.
    </td>
    <td width="50%">
      <img src="docs/images/studio-materials.png" alt="Klang Studio — 16x16 재질 매트릭스" width="100%" /><br />
      <b>2. 16×16 재질 폴리 매트릭스</b> — 타격 재질 × 피격 재질 × 6종 노면을 클릭해 바로 들어보고, <code>S</code> 키로 긁힘음을 테스트하며 모달 공명 피크를 직접 조율.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/images/studio-mixer.png" alt="Klang Studio — 믹서 &amp; FX 랙" width="100%" /><br />
      <b>3. 계층형 믹서 · 스냅샷 · 더킹</b> — Peak/RMS/LUFS 미터, 실시간 EQ·컴프레서 커브, 사이드체인 더킹 규칙, 스냅샷 블렌딩.
    </td>
    <td width="50%">
      <img src="docs/images/studio-music.png" alt="Klang Studio — 인터랙티브 음악" width="100%" /><br />
      <b>4. 샘플 단위 인터랙티브 음악</b> — 멀티 스템 파형, BPM/마디 클록, 다음 박/마디/마커 양자화 전환 및 브릿지·스팅어 편집.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/images/studio-profiler.png" alt="Klang Studio — 실시간 프로파일러" width="100%" /><br />
      <b>5. 실시간 DSP 프로파일러</b> — 800 µs 예산 대비 블록 처리 시간(p50/p95/p99), 보이스 목록(씬에서 바로 선택), GC 안전 상태, 60초 JSON 녹화.
    </td>
    <td width="50%">
      <img src="docs/images/studio-scene-overlay.png" alt="Klang Studio — 3D 음향 씬 오버레이" width="100%" /><br />
      <b>6. 3D 씬 뷰 음향 오버레이</b> — 음원별 직달·부분차폐·완전차폐 경로(초록/노랑/빨강), 6방향 공간 탐사 레이, 룸 존 와이어프레임 실시간 표시.
    </td>
  </tr>
</table>

---

## 벤치마크

모든 수치는 Apple M4 Max, **48 kHz / 256프레임 버퍼 (실시간 마감 `5,333 µs`)** 환경에서 릴리스 빌드 자동 게이트(`klang-bench` 및 Unity PlayMode 테스트)로 실측한 결과입니다.

### 1. Unity C# GC 완전 면역 (강제 Full GC 10회 중 끊김 `0/10`)

Unity 프로젝트 어딘가에 `OnAudioFilterRead` 컴포넌트가 **단 하나만** 있어도 Unity 오디오 스레드가 관리 런타임에 묶여 버리고, Full GC가 터질 때마다 게임 사운드가 통째로 멈춥니다. Klang은 프리로드된 네이티브 믹서 플러그인(`libaudioplugin_klang`)으로 렌더링하므로 **2.59초짜리 대형 GC 정지 중에도 끊김 `0회`**를 유지합니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-gc-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/bench-gc-light.svg" />
  <img src="docs/images/bench-gc-light.svg" alt="Unity GC 면역 벤치마크" width="100%" />
</picture>

### 2. Rust SIMD 코어 — 512 보이스를 단일 코어 7%로 처리

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-cpu-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/bench-cpu-light.svg" />
  <img src="docs/images/bench-cpu-light.svg" alt="Rust DSP 코어 CPU 및 메모리 벤치마크" width="100%" />
</picture>

<details>
<summary><b>자동 검증 게이트 상세 (N1–N6, 링크 증명)</b></summary>

- **N1 제로 할당**: 보이스 스틸링 `1,706`회 포함 `10,000` 콜백 연속 렌더링 동안 오디오 스레드 힙 할당 **`0 B`**.
- **N2 처리 지연**: 논리 `512` / 실보이스 `64` + 8 EQ + FDN-8 리버브 + 마스터 리미터 → 실시간 신디사이저와 공간 음향을 모두 켠 상태에서 **p50 `371 µs`**, **p99 `451 µs` CPU (`461 µs` wall)**.
- **N3 블록 독립 결정론**: 버퍼 크기 `1, 64, 255, 256, 1024, 4096` 전 구간 `4,833,280` 프레임 **비트 단위 100% 동일**.
- **N4 퍼즈 안정성**: 악의적 C ABI 입력 `33만+` 회 + 디버그 오버플로 검사 `79만+` 회 → **패닉 `0`, NaN `0`**.
- **N5 트루피크 리미터**: 64개 풀스케일 화이트노이즈 동시 입력 시 독립 32× sinc 실측 **`-0.379 dBTP`** (클리핑 0).
- **N6 무클릭 편집**: 급정지·스틸·시크·스냅샷·EQ 급변 전 구간 팝/클릭 노이즈 0.
- **No-Panic 링크 증명**: `verify-no-panic` 릴리스 링크 통과 — 최종 DSP 바이너리 안에 패닉 분기 자체가 컴파일 단계에서 존재하지 않음을 수학적으로 보증.

</details>

---

## Unity 6 &amp; Unity 7 (CoreCLR) 대응

Klang은 특정 Unity 버전에 묶이지 않고 **Unity 6부터 CoreCLR 기반 Unity 7 이후까지** 자연스럽게 이어지도록 설계했습니다.

- **런타임 독립적 Blittable C ABI (`klang.h`)**: C#↔Rust 경계는 순수 순차 값 타입(`#[repr(C)]` ↔ `LayoutKind.Sequential`)만 오갑니다. Mono 내부 API나 관리 힙 피닝, 관리 오디오 콜백 의존성이 **0%**입니다.
- **Unity 7 CoreCLR 시너지**: CoreCLR(.NET)로 전환되면 Blittable P/Invoke 오버헤드가 더 줄어들고 `[SuppressGCTransition]` / `[LibraryImport]` 최적화 경로까지 바로 열립니다. 또한 CoreCLR의 GC가 Mono보다 훨씬 빨라지더라도 Gen2 압축·LOH 정지는 여전히 존재하므로, Klang은 오디오 스레드를 네이티브에 격리합니다. U4 게이트로 **Mono(에디터·플레이어)와 CoreCLR(Unity 7000.0.0b2 에디터)에서 끊김 `0/10`**을 확인했습니다. IL2CPP도 같은 경로를 쓰지만 아직 측정하지 않았습니다.
- **차세대 에디터 &amp; 잡 스택**: `Klang Studio`는 구 IMGUI 없이 100% **UI Toolkit**으로 작성됐고, 성능 측정은 런타임 공통 `ProfilerRecorder`를 쓰며, 네이티브 출력은 순수 버퍼 렌더링 함수(`klang_engine_render_interleaved_f32`) 뒤에 추상화되어 있어 Unity 7 오디오 백엔드 변화에도 사용자 API 변경 없이 대응합니다.

---

## 설치 (OpenUPM &amp; UPM)

> **지금까지 검증한 환경:** Apple 실리콘 macOS의 에디터와 Mono 플레이어입니다. Windows, Linux, 모바일, IL2CPP에서는 아직 실행해 보지 않았습니다.

**Unity 6000.0 이상** (Unity 6+ · Unity 7 CoreCLR 대비). 모든 릴리스는 **SemVer (`vMAJOR.MINOR.PATCH`)** 태그와 GitHub Release 자동 빌드로 관리합니다.

### 방법 1: OpenUPM CLI *(권장)*

```bash
openupm add com.kwanjoong.klang
```

<details>
<summary>또는 <code>Packages/manifest.json</code>에 직접 추가</summary>

```json
{
  "scopedRegistries": [
    {
      "name": "package.openupm.com",
      "url": "https://package.openupm.com",
      "scopes": ["com.kwanjoong.klang"]
    }
  ],
  "dependencies": {
    "com.kwanjoong.klang": "0.1.0"
  }
}
```

</details>

### 방법 2: Unity Package Manager (Git URL — 릴리스 태그 고정)

**Window → Package Manager → `+` → Add package from git URL**에서 버전 태그를 붙여 설치합니다:

```text
https://github.com/kwan3854/Unity-Klang.git?path=/Packages/com.kwanjoong.klang#v0.1.0
```

> **권장:** 실제 프로젝트에서는 항상 릴리스 태그(`#v0.1.0`)를 고정해 사용하세요. OpenUPM 등록 및 릴리스 자동화 절차는 [OpenUPM 릴리스 가이드](docs/OPENUPM_RELEASE.md)에 정리해 두었습니다.

---

## 빠른 시작 (제로-할당 C#)

문자열 해시는 `static readonly KlangId`로 한 번만 계산하고, 실패는 예외 대신 자체 `readonly struct KlangResult<T>`로 받습니다(`NOPE`의 `Result<T>`와 이름 충돌 없음). 게임플레이 핫 패스에서 **GC 할당은 `0 B`**입니다. `KlangRuntimeHost.Engine`이 엔진을 시작하며 아래 세 인터페이스를 모두 구현합니다. 뱅크 준비는 [빠른 시작](docs/QUICKSTART.md)을 참고하세요.

```csharp
using Klang;
using UnityEngine;

public sealed class KitchenAudio
{
    private static readonly KlangId PotHit     = KlangId.From("Foley/Pot/Hit");
    private static readonly KlangId MusicFight = KlangId.From("Music/Combat");

    // 1. 3D 공간에 사운드 이벤트 재생 (GC 할당 0 B)
    public KlangResult PlayEvent(IKlangEngine engine, Vector3 worldPos, out KlangHandle voice)
    {
        var res = engine.Play(new KlangPlayRequest(PotHit).At(worldPos));
        return res.TryGetValue(out voice) ? KlangResult.Ok : KlangResult.Fail(res.Error);
    }

    // 2. WAV 샘플 없이도 재질 충돌만으로 실시간 물리 공명 합성!
    public void OnMalletBonkPot(IKlangFoley foley, Vector3 hitPos, float speed)
    {
        foley.Strike(new KlangImpact(
            striker: KlangMaterialKind.WoodHard,
            target:  KlangMaterialKind.EnamelPot,
            position: hitPos,
            normalSpeed: speed,
            effectiveMass: 0.5f,
            modifier: KlangSurfaceModifier.Dry));
    }

    // 3. 다음 마디 정박에 맞춰 전투 BGM으로 자연 전환 (드리프트 0 샘플)
    public void EnterCombat(IKlangMusic music)
    {
        music.TransitionTo(MusicFight, KlangQuantize.NextBar);
    }
}
```

---

## 다른 솔루션과 비교

| 항목 | Unity 기본 오디오 | FMOD Studio | Wwise | **Unity-Klang** |
|---|:---:|:---:|:---:|:---:|
| 라이선스 / 로열티 | 기본 포함 | 매출 구간 과금 | 매출 구간 과금 | **MIT · 영구 무료** |
| 별도 외부 저작 앱 | 없음 | 필수 설치 | 필수 설치 | **Unity 내장 DAW (UI Toolkit)** |
| Git 협업 / Diff | 제한적 | 바이너리 뱅크 | XML + 바이너리 | **텍스트 ScriptableObject** |
| GC 오디오 끊김 면역 | C# 콜백 시 끊김 | 지원 | 지원 | **완전 면역 (`0/10` 끊김)** |
| 물리 기반 모달 폴리 합성 | 없음 | 없음 | 유료 플러그인 | **기본 내장 (16×16 매트릭스)** |
| 레이트레이싱 3D 공간음향 | 외부 에셋 | 외부 에셋 | Reflect (유료) | **기본 내장 (Burst 61-레이)** |
| 멀티 스템 인터랙티브 음악 | 직접 구현 | 지원 | 지원 | **기본 내장 (드리프트 0)** |

자세한 트레이드오프 비교 → [경쟁 분석 매트릭스](docs/COMPETITIVE_MATRIX.md) · [FMOD/Wwise 이전 가이드](docs/MIGRATING_FROM_FMOD_WWISE.md)

---

## 로드맵

- **`v0.1.0` (현재 통합 검증 중)**: 52개 C ABI 풀 Rust DSP 코어, 모달·마찰·유체·Gibberish 실시간 합성, HRTF + 초기 반사음, 단일 프리로드 `libaudioplugin_klang`, 5탭 `Klang Studio` DAW, Burst 61-레이 스캐너, `.klangbank` 베이커/CLI, CC0 Foley 샘플 57종.
- **`v0.2.0` (상용 풀스펙 업그레이드 — [SPEC 04](docs/SPEC_04_COMMERCIAL_UPGRADE.md))**:
  1. **Ambisonics 3D 사운드필드 통합 디코딩** (64 공간 보이스 CPU **`7.9×` 절감**, 128 실보이스 `0.8 ms`)
  2. **이벤트 폴리포니 · 쿨다운 · HDR 오디오** (동적 라우드니스 윈도잉)
  3. **Opus / Vorbis / ADPCM 비동기 디스크 스트리밍** (`unsafe-libopus` `390×` 실시간 속도)
  4. **Shuffle / Switch / Blend 컨테이너 + RTPC Seek &amp; LFO 변조**
  5. **룸 &amp; 포탈 음향 회절** (문 틈새를 따라 자연스럽게 꺾여 들리는 소리)
  6. **SIMD SoA 보이스 배칭 + Addressables / UniTask 뱅크 로더**
  7. **LiveLink 원격 프로파일러** (빌드된 PC·모바일 플레이어에 Klang Studio 실시간 접속)

---

## 문서

- [빠른 시작 (Quickstart)](docs/QUICKSTART.md) — 첫 이벤트 재생, 오프라인 WAV 렌더링, 패키지 설정
- [아키텍처 개요](docs/ARCHITECTURE_OVERVIEW.md) — 스레딩 모델, 메모리 예산, 네이티브 ABI
- [FMOD / Wwise 이전 가이드](docs/MIGRATING_FROM_FMOD_WWISE.md) — 개념 대응표 및 오디오 스레드 GC 점검표
- [OpenUPM &amp; SemVer 릴리스 가이드](docs/OPENUPM_RELEASE.md) — 버전 관리, 태그 배포, OpenUPM 등록
- [Foley Playground 샘플](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) — 예제 스크립트 및 CC0 WAV 57종
- [변경 이력 (CHANGELOG)](CHANGELOG.md) · [기여 가이드](CONTRIBUTING.md) · [제3자 고지](Third-Party%20Notices.txt)

---

## 라이선스

코드, 셰이더, Klang Studio 툴은 **[MIT 라이선스](LICENSE)**로 배포됩니다.  
Foley Playground에 포함된 자체 제작 WAV 음원은 **[CC0-1.0](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json)** 퍼블릭 도메인입니다.
