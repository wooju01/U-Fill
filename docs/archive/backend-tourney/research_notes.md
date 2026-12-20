# 프롬프팅 vs 하네스: 외부 자료 조사 메모 (2026-12-16)

## 1. ReAct 원논문 (Yao et al., 2022, ICLR 2023)
- 작은 모델(8/62B)에서 프롬프트만 쓴 ReAct는 4개 방식 중 최하. 이유는 in-context 예시만으로 추론+행동을 동시에 배우기 어려워서.
- 3,000개 성공 궤적으로 파인튜닝하면 역전해서 최상이 됨. 파인튜닝된 8B가 62B 프롬프팅을 전부 이김.
- 시사점: 2~4B 모델에 이유+행동 루프를 프롬프트만으로 맡기는 건 논문에서도 최악의 조합. 프롬프트로 다 걷는 대신 (a) 루프를 코드로 조이거나 (b) 파인튜닝이 정답에 가까움.

## 2. 라우터 아키텍처 (업계 정석: 캐스케이드)
- 싼 결정적 검사 → 작은 결정 모델 → 큰 모델 순. 라우터는 "정확히 분류하는 가장 싼 것" (작은 모델+구조화 출력, 파인튜닝 분류기, 명백한 케이스의 키워드 룰).
- 라벨은 5~15개로 작게, 상호배타적으로. 지금 judge 7 verdict는 이 범위 안.
- 시사점: 키워드 룰 전면 제거가 아니라 "명백한 케이스는 룰, 애매한 건 모델"이 정석. 지금 구조(judge + 규칙 폴백)는 방향이 맞음.

## 3. 가드레일 (NeMo Guardrails: input/dialog/retrieval/execution/output 5단)
- 의료 같은 규제 영역은 대화 흐름 자체를 코드로 정의하는 게 표준. 지금 chat_guard는 output rail, plan/symptom 규칙은 dialog+retrieval rail에 해당.
- 시사점: 안전(D) 규칙을 코드로 남기는 건 보수적 선택이 아니라 업계 표준.

## 4. 에이전트 실패 모드 대처 (실전 패턴)
- 생각-행동 불일치: 매 턴 목표를 다시 제시. 빈손 반복 호출(소형 모델이 실패한 호출을 그대로 반복한다는 2025 보고도 있음): 하네스가 실패 기록을 지우거나 다음 도구로 강제 이동. 지금 rule_next의 dedup/다음자료 이동이 정확히 이 역할.
- 실패를 1급 출력으로: 도구 실패를 구조화해서 모델이 추론 가능하게. 폴백은 신뢰도 순(내부 문서 → 실시간 API → 외부), 루프에 예산.
- 시사점: rule_next를 걷으면 "같은 빈 검색 반복"이 돌아올 가능성이 큼. 토너먼트 v03 이후 케이스로 확인 중.

## 결론 (조사 기반 제안)
1. 루프 예산·검색어 중복 제거·도구 실패 폴백은 코드로 유지 (논문+실전 패턴이 뒷받침).
2. 라우팅은 캐스케이드 유지: 명백한 건 규칙, 애매한 건 judge/plan 모델.
3. 표현·완곡어·이어묻기·증상 바꿔말하기는 프롬프트로 (토너먼트로 측정 중).
4. 중기적으로 파인튜닝용 궤적(chat_eval 통과 로그)을 쌓아두면 3,000개가 아니라 수백 개라도 소형 모델 판단이 좋아질 여지가 있음.

## 5. 추가 논문 (2차 조사)
- FireAct (Chen et al., 2023): 여러 태스크·프롬프팅 방식의 궤적을 ReAct 형식으로 통일해 파인튜닝. 데이터 다양성이 성능을 올림. 우리 궤적 수집 방식과 호환.
- AgentTuning (Zeng et al., 2023): AgentInstruct로 범용 에이전트 능력을 튜닝. 일반 대화 능력을 깨지 않고 에이전트 능력을 얹는 법.
- α-UMi / "Small LLMs Are Weak Tool Learners" (EMNLP 2024): planner·caller·summarizer로 역할을 쪼개 각자 작은 LLM(7B×3)이 통짜 13B를 이기고 GPT-3.5급. 지금 judge→plan→answer 구조와 같은 발상이라 유지 근거가 됨.
- TinyLLM (2025): 엣지 SLM 에이전트 BFCL 평가. SFT가 유효, 3B급 최강은 xLAM-2-3B.
- Feedback That Backfires (2026): 소형 에이전트가 실패한 호출을 그대로 반복. 하네스가 실패 호출 원문을 지우고 설명으로 바꿔야 76% 해소. rule_next의 dedup·다음자료 이동과 같은 방향.

## 7. 최신 (2025-2026) — 이번에 추가로 확인
- SLM 에이전트 서베이 (Sharma & Mehta, Oct 2025, arXiv:2510.03847): 스키마·API 제약 정확도가 목표면 SLM이 충분하고 종종 더 낫다. guided decoding + 엄격 JSON 스키마 + validator-first 도구 실행이 대형 모델과 격차를 메움. 권장 패턴 = schema-first prompting, type-safe 도구 레지스트리, SLM-default + LLM-fallback, uncertainty-aware routing. 단 long-horizon planning·open-domain 추론은 폴백 필요.
- LLM-as-Code (Qi et al., Jun-Nov 2026, arXiv:2606.15874): 루프·분기·순서를 확률 시스템에 맡기는 게 불안정의 원인이라, 더 좋은 프롬프트·더 강한 모델로도 신뢰성을 보장할 수 없음. 프로그램이 제어 흐름을 갖고 LLM은 범위 안의 적응 부품으로만 호출. 지금 하네스 유지론의 정면 근거.
- Harness Engineering (Dhage, 2026, arXiv:2608.26197): 유한상태 컨트롤러 + 상태당 단일 도구 강제 + 출력 검증 + bounded retry로 결정성을 측정. rule_next·MAX_STEPS·dedup이 정확히 이 레이어.
- AAAI 2026 워크숍: 파인튜닝된 350M이 ToolBench 77.55%로 ChatGPT-CoT(26%) 등을 압도. 소형이라도 궤적 튜닝이 답.
- ATLAS-RTC / FACT (2026): 디코딩 단계 강제 함수호출로 스키마 유효율 100%. llama.cpp도 grammar/guided 옵션으로 같은 방향 가능.

## 6. 검증된 결정·판단용 소형 모델 리스트
- 도구호출 정확도 (BFCL 기준): xLAM-2-3b-fc-r (전체 ~65%, non-live AST 88%, multi-turn 56%) — 3B급 최강. xLAM-1B (구 BFCL ~74%) — 가벼운 AST용. Qwen3-4B 프롬프트 방식 (~62%). Granite 3.x 8B (~80~82%). Qwen2.5-Coder-7B+FunRL (86%).
- 안전 분류기: Llama Guard 3 (1B·8B, Ollama 1.6GB부터, MLCommons 13~14개 위험 분류, 자해 포함, input+output 양쪽). 응급·자해 입력 레일 후보.
- 라우터 패턴: 작은 모델+구조화 출력이 정석. 지금 judge가 이미 이 패턴이라 모델만 갈아끼우면 됨.
- 우리 매핑: judge(라우터)는 유지, plan/decide 슬롯에 xLAM·Qwen급 FC 특화 소형 모델을 후보로, 응급 입력 레일에 Llama Guard 1B급 분류기를 후보로.
