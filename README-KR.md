<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/klang-header-dark.svg" />
  <img src="docs/images/klang-header-light.svg" alt="Klang · Unity용 Rust 네이티브 오디오 미들웨어" width="100%" />
</picture>

[English](README.md) · **한국어** · [설치](#설치) · [첫 소리 재생하기](#첫-소리-재생하기) · [Klang Studio](#klang-studio) · [측정 결과](#측정-결과)

**Klang 0.2.0**은 MIT 라이선스로 공개한 Unity용 오디오 엔진입니다. Unity 에디터에서 사운드 이벤트를 만들고, 버스를 믹싱하고, 장면에 맞춰 음악을 전환할 수 있습니다. C# API가 C ABI를 통해 명령을 보내면 Unity 오디오 스레드에서 Rust 믹서가 소리를 처리합니다.

[출시 전 재생 설정 안내](docs/PLAYBACK_SETTINGS.md)에서 음원 방향, 클립 페이드, 스냅샷 전환 시간, 가중치와 반복 제한, 음악 재생 중 출력 장치 변경을 확인하세요.

## 0.2.0의 주요 변경 사항

옆방에서 유리병이 든 상자가 쏟아집니다. 첫 충돌음은 선명하게 들리되, 뒤이어 병 수십 개가 부딪혀도 대사가 묻히지 않아야 합니다. 문을 열면 소리가 어디서 나는지도 짐작할 수 있어야 하죠.

| 만들고 싶은 소리 | 설정 방법 |
|---|---|
| 재질에 따라 달라지는 충돌음 | 16 × 16 재질 조합표에서 공명 특성을 고르고 녹음한 소리를 섞습니다. 부딪히는 속도와 유효 질량, 표면 상태에 따라 소리가 달라집니다. 접촉이 이어지면 구르거나 긁히는 소리를 더할 수 있습니다. |
| 한꺼번에 쏟아지는 소리 | 이벤트별 최소 재생 간격과 그룹별 동시 재생 수, 재생을 허용할 최소 음량을 지정합니다. 엔진이 각 레이어를 시작하기 전에 조건을 검사합니다. HDR 믹서에서는 큰 소리가 날 때 작은 소리를 얼마나 살릴지 조절합니다. |
| 반복해도 조금씩 달라지는 효과음 | 셔플에서 같은 클립을 다시 뽑기까지의 간격을 정하거나, 게임 상태에 따라 레이어를 섞고 전환합니다. RTPC, LFO, 엔벌로프와 난수로 음량, 피치, 필터를 조절할 수 있습니다. |
| 문 너머에서 들리는 소리 | 문틀에 `KlangPortal`을 배치하고 양쪽 방을 지정합니다. 경첩을 연결하거나 `openness`를 직접 바꾸면 문을 통과하는 소리와 모서리를 돌아오는 회절음이 함께 달라집니다. |
| 헤드폰으로 듣는 군중 소리 | `soundfieldOrder`를 1로 설정하면 1차 앰비소닉스(FOA), 2로 설정하면 2차 앰비소닉스(HOA)를 사용합니다. 여러 음원을 한 번에 바이노럴로 디코딩하고 일부 음원에는 HRTF를 개별 적용할 수 있습니다. SimpleFreeFieldHRIR 형식의 SOFA 파일을 가져와 직접 측정한 HRTF도 쓸 수 있습니다. |
| 기기에서 실행 중인 믹스 | 지원하는 CPU에서는 8레인 SIMD로 여러 음원의 필터를 한 번에 처리합니다. Klang Studio의 LiveLink 프로파일러를 개발용 플레이어에 연결하면 재생 중인 음원과 포털 경로, 단계별 처리 시간을 볼 수 있습니다. |

믹서는 최대 32개 버스, 센드, 사이드체인 더킹, 스냅샷과 마스터 트루 피크 리미터를 지원합니다. 음악은 최대 8개 스템을 겹치고 박자, 마디, 마커에 맞춰 전환할 수 있습니다. 근거리 음성 채팅에는 별도 전송 모듈에서 받은 PCM을 입력합니다.

<details>
<summary>Unity와 네이티브 믹서의 역할</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/arch-dark.svg" />
  <img src="docs/images/arch-light.svg" alt="Unity와 네이티브 믹서의 역할" width="100%" />
</picture>
</details>

## 설치

데스크톱용 패키지가 공개되면 [GitHub 릴리스](https://github.com/kwan3854/Unity-Klang/releases)에서 **`com.kwanjoong.klang-0.2.0.tgz`**를 내려받으세요. Unity 패키지 관리자에서 **Install package from tarball**을 선택하고 파일을 엽니다. 릴리스 빌드에는 macOS 유니버설, Windows x64, Linux x64용 네이티브 플러그인과 `klang-bake`가 들어갑니다.

Git 패키지에는 macOS용 플러그인과 변환 도구가 들어 있습니다. 소스에서 직접 빌드하려면 사용할 운영체제에서 `bash scripts/build-native.sh --tools`를 실행하세요. 그런 다음 **Install package from disk**에서 [package.json](Packages/com.kwanjoong.klang/package.json)을 선택합니다. OpenUPM 등록과 검증 절차는 [릴리스 가이드](docs/OPENUPM_RELEASE.md)에 정리했습니다.

**0.1에서 업그레이드할 때** · ABI 1.1에 맞춰 C# 패키지와 네이티브 플러그인을 함께 업데이트하세요. 오디오 클립이 있는 뱅크는 형식 버전 2로 다시 빌드하고, 같은 빌드에서 나온 `.klangbank`와 `.klangmedia`를 함께 배포하세요.

## 첫 소리 재생하기

1. 패키지 관리자에서 **Klang Audio → Samples → Foley Playground**를 열고 **Import**를 누르세요. 샘플에는 직접 만든 씬에 적용할 수 있는 [CC0 녹음 파일 57개와 C# 예제 3개](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md)가 들어 있습니다.
2. [시작 가이드](docs/QUICKSTART.md)를 따라 리스너를 추가하고 `Resources/KlangSettings`에서 뱅크를 지정합니다. `Foley/Pot/Hit` 이벤트를 만들거나 코드의 키를 기존 이벤트 이름으로 바꾸세요.
3. 어셈블리에 `Klang.Runtime` 참조를 추가하고 플레이 모드에서 `KitchenAudio.Hit`을 호출합니다.

```csharp
using Klang;
using UnityEngine;

public static class KitchenAudio
{
    private static readonly KlangId PotHit = KlangId.From("Foley/Pot/Hit");

    public static KlangResult<KlangHandle> Hit(Vector3 point)
        => KlangRuntimeHost.Engine.Play(new KlangPlayRequest(PotHit).At(point));
}
```

반환값에서 `TryGetValue(out var handle)`을 호출하세요. 결과가 false이면 `Error`를 확인해 재생 간격이나 동시 재생 수 제한에 걸렸는지, 이벤트를 찾지 못했는지 구분할 수 있습니다. 폴리와 음악 기능은 같은 엔진의 `IKlangFoley`, `IKlangMusic` 인터페이스로 사용합니다.

## 미디어 뱅크

샘플 데이터를 읽을 수 있도록 모노 또는 스테레오 클립을 임포트하세요. Auto는 원본 샘플 레이트를 기준으로 길이를 계산하고 모든 채널의 전체 구간을 평가합니다.

| 클립 길이 | Auto 저장 방식 |
|---|---|
| 0.5초 이하 | PCM으로 메모리에 보관 |
| 0.5초 초과 10초 이하 | IMA ADPCM으로 압축해 메모리에 보관합니다. 신호 대 잡음비(SNR)가 25 dB 미만이면 경고를 표시하고 원본 PCM으로 저장합니다. |
| 10초 초과 | Vorbis 스트리밍 |

고품질 리샘플링이나 피치 밉맵을 켠 클립은 PCM으로 저장합니다. Opus 스트리밍을 직접 선택하려면 48 kHz 클립이 필요합니다. 뱅크를 추가로 불러올 때는 뱅크마다 `KlangDirectBankLoader`를 하나씩 만드세요. `Begin`이 반환한 티켓으로 매 프레임 `Poll`을 호출합니다. 사용이 끝나면 `Release`를 호출하고 상태가 `Released`로 바뀔 때까지 엔진 업데이트를 계속하세요. Addressables와 UniTask는 선택 사항입니다.

## Klang Studio

**Window → Klang → Klang Studio**에서 레이어별로 소리를 들어 보고, 재질 조합과 믹서를 편집하고, 음악 전환 시점을 정합니다. 개발용 빌드에서 LiveLink를 켜면 설정을 에셋에 저장하기 전에 실제 기기에서 들어 볼 수 있습니다. 원격 연결에는 신뢰할 수 있는 네트워크를 사용하세요.

<table>
  <tr>
    <td width="50%"><img src="docs/images/studio-events.png" alt="이벤트 그래프와 파라미터" width="100%" /><br />이벤트 그래프와 파라미터</td>
    <td width="50%"><img src="docs/images/studio-materials.png" alt="재질별 충돌음 편집" width="100%" /><br />재질별 충돌음 편집</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/studio-mixer.png" alt="믹서와 이펙트" width="100%" /><br />믹서와 이펙트</td>
    <td width="50%"><img src="docs/images/studio-music.png" alt="음악 전환과 스템" width="100%" /><br />음악 전환과 스템</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/studio-profiler.png" alt="LiveLink 프로파일러" width="100%" /><br />LiveLink 프로파일러</td>
    <td width="50%"><img src="docs/images/studio-scene-overlay.png" alt="씬 뷰 음향 경로" width="100%" /><br />씬 뷰 음향 경로</td>
  </tr>
</table>

## 측정 결과

macOS arm64 환경의 Apple M4 Max에서 음원 128개를 동시에 믹싱했을 때 릴리스 빌드의 블록 처리 시간은 **p99 기준 490 µs**였습니다. 전체 슬롯은 512개로 설정하고 2차 사운드필드, 음원 8개의 개별 HRTF, 음원 64개의 초기 반사를 켰습니다. 모든 기능을 켠 메모리 테스트에서는 동시 믹싱 음원 64개와 16,384프레임짜리 링 버퍼 16개를 사용해 **15.75 MiB**를 측정했습니다. 원본 클립과 스트림 시작 구간의 캐시는 제외한 값입니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-cpu-dark.svg" />
  <img src="docs/images/bench-cpu-light.svg" alt="동시 믹싱 음원 수에 따른 블록 처리 시간" width="100%" />
</picture>

Unity 6(6000.3.30f1)와 Unity 7 CoreCLR(7000.0.0b2) 모두 별도로 실행한 Studio 화면 캡처 6건을 포함해 EditMode 675건과 PlayMode 14건을 통과했습니다. ABI 1.0으로 렌더링한 60초 분량의 네이티브 기준 WAV와 이번 출력은 바이트 단위로 일치했고, 이벤트 5,931개의 내용과 순서도 같았습니다. 한 대의 Mac에서 얻은 에디터 결과이므로 실제 배포할 플레이어와 스크립팅 백엔드에서도 확인하세요.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-gc-dark.svg" />
  <img src="docs/images/bench-gc-light.svg" alt="GC 강제 실행 10회 동안 관찰한 오디오 끊김" width="100%" />
</picture>

**목표에 미치지 못한 항목** · 두 필터의 차단 주파수를 동시에 바꾸면 처리 속도가 4.65배 빨라져 목표인 5배에 못 미쳤습니다. 읽기 지연을 적용한 스트림 16개를 재생했을 때 첫 실행에서 버퍼 부족이 한 번 발생했고 재실행에서는 발생하지 않았습니다. 다른 작업이 함께 실행 중인 이 기기에서 ADPCM과 Opus 퍼즈 테스트의 최대 경과 시간이 100 ms를 넘었습니다.

기본 설정에서는 전체 슬롯 512개 중 최대 64개 음원을 동시에 믹싱합니다. ABI 1.1에서는 이 값을 최대 256개까지 높일 수 있습니다. 변경하기 전에 대상 기기에서 실제 믹스의 처리 시간을 확인하세요. Klang의 네이티브 콜백은 C# 밖에서 실행되지만, 프로젝트의 다른 관리형 오디오 콜백이 믹서에 영향을 줄 수 있습니다. **공간 음향과 코덱의 음질은 아직 청취 평가로 검증하지 않았습니다.**

[벤치마크 데이터](docs/benchmarks.json) · [아키텍처](docs/ARCHITECTURE_OVERVIEW.md) · [검증 기준](docs/SPEC_04_COMMERCIAL_UPGRADE.md) · [FMOD 및 Wwise에서 이전하기](docs/MIGRATING_FROM_FMOD_WWISE.md) · [기능 비교](docs/COMPETITIVE_MATRIX.md)

## 라이선스

Klang 코드와 도구에는 [MIT](LICENSE), 샘플 녹음에는 [CC0](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json)가 적용됩니다. [제3자 고지](Third-Party%20Notices.txt) · [변경 내역](CHANGELOG.md) · [기여 가이드](CONTRIBUTING.md)
