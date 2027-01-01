# debrid

Evidence: `blood test engine/debrid` from `blood/` (native), 37 pass (Rust area has 20); `blood check` clean.
All Blood files are under `engine/debrid/`.

| Rust file | Blood file | State |
| --- | --- | --- |
| debrid_provider.rs | debrid_provider.blood, debrid_provider_apis.blood | done |
| debrid_url_encoding.rs | debrid_url_encoding.blood | done |
| debrid_magnet_builder.rs | debrid_magnet_builder.blood | done |
| debrid_api_models.rs | debrid_api_models.blood | done |
| debrid_api_clients.rs | debrid_api_clients.blood | done; see notes |
| debrid_file_selectors.rs | debrid_file_selectors.blood | done |
| debrid_settings.rs | debrid_settings.blood, debrid_settings_rules.blood, debrid_settings_storage.blood | done |
| debrid_settings_repository.rs | debrid_settings_repository.blood | done; see notes |
| debrid_stream_template_engine.rs | debrid_stream_template_engine.blood | done |
| debrid_stream_language_tables.rs, _detector.rs | same names | done |
| debrid_stream_formatter.rs | debrid_stream_formatter.blood | done |
| debrid_stream_presentation.rs | debrid_stream_presentation.blood | done |
| debrid_device_auth_flow.rs | debrid_device_auth_flow.blood | done; see notes |
| local_debrid_availability_service.rs | local_debrid_availability_service.blood | done |
| direct_debrid_resolver.rs | direct_debrid_resolver.blood | done |
| direct_debrid_stream_preparer.rs | direct_debrid_stream_preparer.blood | done |
| p2p_streaming.rs | p2p_streaming.blood | done |
| debrid_keys_tests.rs | debrid_settings_repository_tests.blood | done |
| mod.rs `Service` | - | not wired into `App`: the area owns no bridge methods; whoever calls it builds it |

Notes
- No live profile or credential-sync service yet: callers pass the profile and get change flags back.
- Device sign-in saves the new key but does not record it as a credential edit for sync.
- API clients do not follow redirects; an over-long reply reads as cut off. The cloud page fetch is inlined.
- Torbox alias lookups run one after another, not at once.
- The resolver takes the settings as a parameter.
- Presentation, resolver and preparer have no Rust tests; the Blood tests pin current behaviour.
- The preparer's link-fetching loop itself has no test (only its budget and ordering).
