| .env 이름 | 별칭 | 기본값 |
|---|---|---|
| DATABASE_URL | - | 필수 |
| CHAT_MAX_TOKENS | - | 512 |
| MOCK_LLM | USE_MOCK_LLM, mock_llm | False |
| MOCK_EMBEDDING | - | (비우면 MOCK_LLM을 따름) |
| MOCK_DRUG_DB | - | False |
| MOCK_WEB | USE_MOCK_WEB, mock_web | False |
| MOCK_OCR | - | False |
| MOCK_VISION | - | False |
| MOCK_PHARMACY | - | False |
| OCR_BASE_URL | - | (비우면 미설정) |
| OCR_MODEL | - | datalab-to/surya-ocr-2.5 |
| OCR_TIMEOUT_SECONDS | - | 300 |
| VISION_BASE_URL | - | (비우면 미설정) |
| VISION_MODEL | - | qwen-vl |
| VISION_TIMEOUT_SECONDS | - | 300 |
| LLM_BASE_URL | - | 필수 |
| USE_MOCK_DB | - | True |
| EMBEDDING_DIM | - | 필수 |
| WEB_SEARCH_PROVIDER | - | wikipedia |
| NAVER_API_URL | - | https://naverapihub.apigw.ntruss.com |
| NAVER_API_KEY_ID | - | (비우면 미설정) |
| NAVER_API_KEY | - | (비우면 미설정) |
| WIKI_API_URL | - | https://ko.wikipedia.org/w/api.php |
| WIKI_USER_AGENT | - | (비우면 미설정) |
| WEB_SEARCH_MAX_RESULTS | - | 3 |
| DATA_GO_KR_API_KEY | - | (비우면 미설정) |
| E_DRUG_API_URL | - | https://apis.data.go.kr/1471000/DrbEasyDrugInfoService/getDrbEasyDrugList |
| DRUG_PERMIT_API_URL | - | https://apis.data.go.kr/1471000/DrugPrdtPrmsnInfoService08/getDrugPrdtPrmsnDtlInq08 |
| DUR_API_URL | - | (비우면 미설정) |
| DUR_API_KEY | - | (비우면 미설정) |
| DUR_INGREDIENT_API_URL | - | https://apis.data.go.kr/1471000/DURIrdntInfoService03 |
| PILL_ID_API_URL | - | https://apis.data.go.kr/1471000/MdcinGrnIdntfcInfoService03 |
| PILL_ID_API_KEY | - | (비우면 미설정) |
| ANIMAL_API_URL | - | (비우면 미설정) |
| ANIMAL_API_PATH | - | (비우면 미설정) |
| ANIMAL_API_KEY | - | (비우면 미설정) |
| PHARMACY_API_KEY | - | (비우면 미설정) |
| PHARMACY_API_URL | - | https://apis.data.go.kr/B552657/ErmctInsttInfoInqireService |
| PHARMACY_TIMEOUT_SECONDS | - | 20.0 |
| HOSPITAL_API_KEY | - | (비우면 미설정) |
| HOSPITAL_API_URL | - | https://apis.data.go.kr/B552657/HsptlAsembySearchService |
| JWT_SECRET_KEY | - | 필수 |
| JWT_EXPIRE_MINUTES | - | 60 |
| JWT_ABSOLUTE_LIFETIME_HOURS | - | 24 |
| REQUEST_TIMEOUT_SECONDS | - | 필수 |
| DRUG_LABEL_TIMEOUT_SECONDS | - | 30.0 |
| LOG_LEVEL | - | INFO |
| ENABLE_PLANT | - | False |
| ENABLE_DOCS | - | False |

주의: `POSTGRES_USER`·`POSTGRES_PASSWORD`·`POSTGRES_DB`는 docker-compose용이며
`Settings`가 읽지 않는다. DB 접속은 `DATABASE_URL` 하나로만 읽는다.
부분별 mock: llm, embedding, drug_db, web, ocr, pharmacy, vision (미기재 시 실제). USE_MOCK 전체 전환은 제거됨.
