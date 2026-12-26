# Unity-Klang

**Unity 6용 물리 기반 폴리와 공간 음향** · [MIT](LICENSE) · `com.kwanjoong.klang` · `0.1.0-preview.1`

[English](README.md) · **한국어** | [빠른 시작](docs/QUICKSTART.md) · [폴리 플레이그라운드](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) · [FMOD·Wwise에서 이전하기](docs/MIGRATING_FROM_FMOD_WWISE.md) · [아키텍처](docs/ARCHITECTURE_OVERVIEW.md)

나무망치로 [법랑 냄비](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_enamel_pot_01.wav)와 [안전모](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_hard_hat_01.wav)를 같은 세기로 쳐 보세요. 맞는 물체의 재질만 바꿔도 첫 타격음과 음높이, 소리가 잦아드는 시간이 달라집니다. 소리를 내는 물체를 그대로 두고 문을 지나가면 이번에는 방의 울림이 바뀝니다.

Klang은 실시간 신호 처리를 Rust SIMD 코어에 맡기고, 사운드 설정은 Git에서 변경 내역을 검토할 수 있는 Unity 텍스트 에셋에 담습니다. 네이티브 믹서는 가비지 컬렉션(GC) 중에도 소리가 끊기지 않도록 설계했습니다. 전용 외부 앱에서 `.bank` 파일을 만들 필요가 없고 매출 상한이나 Klang 로열티도 없습니다.

> **소스 프리뷰** 단계입니다. 지금은 [오프라인 렌더러](docs/QUICKSTART.md)를 실행하거나 [CC0 WAV 57개](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json)를 직접 들어 볼 수 있습니다. 패키지에는 C# 인터페이스와 에셋 형식이 들어 있습니다. Unity 재생 호스트와 믹서 플러그인 통합, 에디터용 DAW인 Klang Studio는 개발 중입니다.

## 입력에 따라 달라지는 소리

| 입력 | 처리 방식 |
|---|---|
| 두 물체의 재질과 접촉 정보 | 타격 순간의 짧은 소리로 물체의 고유 진동을 일으키고 자갈, 풀잎, 물 같은 표면음을 더합니다. 타격체 16종 × 대상 16종 × 표면 상태 6종을 구분합니다. 계속 움직이면 판자가 긁히거나 밧줄이 삐걱이는 소리를 합성합니다. |
| 청취자와 움직이는 음원 | 공간 탐사는 방의 여섯 방향과 음원별 직접 경로 다섯 곳에 레이를 쏘도록 설계했습니다. Rust에서 벽 투과음, 헤드폰용 범용 HRTF, 초기 반사음 6개, 공유 FDN-8 잔향을 처리합니다. |
| 디코딩한 팀원 목소리 | 근접 음성 DSP가 모노 PCM을 버퍼링하고 원음, 무전기, 깡통 효과를 적용한 뒤 같은 공간 음향 경로로 보냅니다. 네트워크 전송과 코덱, 에코 제거는 게임에서 담당합니다. |
| 음악과 믹스 | 이벤트, 믹서 버스, 스냅샷, 음악 구간을 ScriptableObject로 정의합니다. Unity 6용 Studio는 편집 원본을 프로젝트에 두고 빌드용 변환 데이터는 Git에서 제외하도록 설계했습니다. |

## Unity 패키지 설치

**Window → Package Manager → + → Install package from git URL**에서 다음 주소를 붙여 넣으세요.

```text
https://github.com/kwan3854/Unity-Klang.git?path=/Packages/com.kwanjoong.klang
```

Unity 6000.0 이상이 필요합니다. [테스트 프로젝트](unity-test-project/Packages/manifest.json)는 6000.3.30f1을 사용합니다. Git 주소는 저장소의 기본 브랜치를 가리킵니다. 네이티브 빌드와 오프라인 청음에는 전체 저장소가 필요합니다.

### 열 줄로 이벤트 재생 요청하기

`Foley/Pot/Hit` 키가 등록된 뱅크와 실행 중인 엔진을 준비합니다. ID를 한 번 계산해 두고 메인 스레드에서 값 형식으로 요청합니다. Unity-NOPE처럼 실패 원인은 반환값으로 확인합니다. 성공했을 때만 핸들을 보관하세요.

```csharp
using Klang;
public static class Pot
{
    private static readonly KlangId Hit = KlangId.From("Foley/Pot/Hit");
    public static KlangResult Play(IKlangEngine engine, UnityEngine.Vector3 point, out KlangHandle voice)
    {
        var result = engine.Play(new KlangPlayRequest(Hit).At(point));
        return result.TryGetValue(out voice) ? KlangResult.Ok : KlangResult.Fail(result.Error);
    }
}
```

[요청 형식](Packages/com.kwanjoong.klang/Runtime/Core/KlangRequests.cs) · [서비스 인터페이스](Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs) · [오류와 핸들](Packages/com.kwanjoong.klang/Runtime/Core/KlangContracts.cs)

## 네이티브 믹서를 쓰는 이유

Unity 믹서 스레드가 관리 코드 런타임에 연결되지 않도록 재생 경로를 설계했습니다. 전체 GC가 실행되는 동안에도 오디오 처리를 이어 가기 위해서입니다.

```text
Unity C#  ·  메인 스레드  ·  할당 없는 명령
    │  ID, 핸들, 위치와 방향, 파라미터
    ▼
libaudioplugin_klang  ·  Unity C++ 믹서 스레드  ·  네이티브 콜백
    │  단일 바이너리, C ABI
    ▼
Rust SIMD DSP  →  모달 음원  →  공간 믹싱  →  트루 피크 리미터
```

### Unity에서 전체 GC를 강제로 실행한 결과

[Unity 6000.3.30f1, SPEC 03 4.1절](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) · macOS, Apple M4 Max, Mono 에디터 배치 모드, 256프레임 버퍼. 평소 콜백 간격은 5.8 ms였습니다. 간격이 12 ms를 넘으면 끊김으로 집계했습니다.

| 출력 경로 | 전체 GC 10회 중 끊김 | 가장 긴 간격 |
|---|---:|---:|
| `OnAudioFilterRead` | 9/10 | 110 ms |
| `IAudioGenerator` + Burst | 10/10 | 99 ms |
| **Klang 네이티브 믹서 플러그인 경로(시험용 이펙트)** | **0/10** | **5.9 ms** |
| 네이티브 이펙트 + 무관한 `OnAudioFilterRead` 1개 | 9/10 | 87 ms |

**모든 씬과 패키지를 확인하세요.** 관리 코드 오디오 콜백 하나가 전체 믹서에 영향을 줄 수 있습니다. 유휴 상태와 메인 스레드만 80 ms 동안 점유한 대조 실험에서는 끊김이 없었습니다. 이 시험 조건에서 네이티브 출력의 플레이어 및 IL2CPP 검증은 아직 남아 있습니다. 일반적인 증분 GC는 측정 대상에서 제외했습니다.

### 네이티브 처리와 공간 탐사 실측값

Apple M4 Max에서 항목별로 따로 측정한 결과입니다. [측정 조건과 재현 명령](docs/ARCHITECTURE_OVERVIEW.md)

| 시험 | 기록된 결과 |
|---|---:|
| [Rust 렌더러](native/klang-spatial/tests/rt.rs) · 48 kHz, 256프레임, 초기화 제외, 콜백 10,000회 | **할당 0바이트, 해제 0회** |
| [동시 음원 32개](native/klang-spatial/tests/speed.rs) · 각 8모드, 전파 필터, 방향이 변하는 HRTF, 초기 반사음 6개, 공유 FDN-8 · 릴리스 빌드, 48 kHz, 256프레임, 2,000블록 | **블록당 경과 시간 평균 0.437 ms / p99 0.483 ms** |
| [마스터 리미터](docs/SPEC_01_DSP_AND_ABI.md) · 8배 오버샘플링, 상한 −0.3 dBTP, 48 kHz에서 +12 dB 백색 잡음 입력, 독립된 32배 미터로 검증 | **−0.50 dBTP** |
| [최적화된 FFI 렌더 진입점](native/klang-ffi/src/lib.rs) · `verify-no-panic` 링크 검사 | **통과** |
| [Unity 에디터 공간 탐사](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) · 레이 61개, 레이당 최대 4개 히트, 박스 200개와 메시 50개, 완료 대기 포함, 결과 집계 제외 | **p95 68 µs** |

음원 32개 수치는 한 번의 측정 기록입니다. 재측정에서는 p99가 1.005 ms였습니다. 두 결과 모두 Unity 믹서 전체의 처리 시간이나 고부하 환경에서의 완료 시한을 보장하지 않습니다.

## 더 알아보기

- [빠른 시작](docs/QUICKSTART.md)에서 WAV 두 개를 렌더링하고 Unity 이벤트를 연결하는 방법을 살펴보세요.
- [이전 가이드](docs/MIGRATING_FROM_FMOD_WWISE.md)에는 이벤트, 뱅크, 믹스 대응표와 오디오 스레드 GC 점검표가 있습니다.
- [아키텍처](docs/ARCHITECTURE_OVERVIEW.md)는 구현된 렌더러와 통합 설계를 구분합니다. [비교표](docs/COMPETITIVE_MATRIX.md)에서 다른 도구와의 차이를 확인할 수 있습니다.
- [기여 방법](CONTRIBUTING.md) · [변경 이력](CHANGELOG.md) · [제3자 고지](Third-Party%20Notices.txt)

코드와 도구는 [MIT](LICENSE), 폴리 플레이그라운드의 자체 제작 WAV는 [CC0-1.0](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json)으로 배포합니다.
