# مراجعة كود GlideSend — 5 ديسمبر 2026

اتراجع الكود كله (حوالي 17,000 سطر Rust، والـ Kotlin، والـ scripts) على 4 أجزاء في نفس الوقت:
- الاستقبال في الـ core: `server.rs` و `folder.rs` و `io.rs` و `sanitize.rs`
- الإرسال والاكتشاف والـ CLI: `client.rs` و `model.rs` و `discovery.rs` و `crypto.rs`
- الواجهة والحالة: `ui.rs` و `state.rs` و `actions.rs` و `notice.rs`
- أندرويد والـ scripts: Kotlin و JNI و `patch_android_project.py` و `release.sh`

كل ملاحظة اتراجعت على الكود نفسه قبل ما تتصلّح. واحدة بس طلعت قرار تصميم مقصود اتغيّر عن وعي: الـ part اللي بيتبعت مرتين كان بيترفض بـ 409، ودلوقتي بيرد "موجود عندي".

**النتيجة:** حوالي 45 ملاحظة.
- **حوالي 35 اتصلّحوا في 0.5.14**، ومعاهم 7 اختبارات جديدة.
- **12 لسه مفتوحين**، كلهم Low أو Medium-low (القسم 2).
- مقترحات refactor بالأولوية والمجهود في القسم 4.

الاختبارات بعد التصليح:
- core + app + CLI: كلها ناجحة (71 للـ app، و65 للـ core).
- clippy نضيف على الماك وعلى أندرويد (aarch64).

---

## 1. اللي اتصلّح في 0.5.14

### High

| المشكلة | كانت فين | التصليح | الاختبار |
|---|---|---|---|
| ملف جه في parts وفشلت تسميته الأخيرة: الـ retry بيبدأ ملف فاضي جديد ويرد 200، فالمُرسِل يفتكره اتبعت والمستقبِل معندوش حاجة | `server.rs` `finalize_received_file` | الملف بيتعلّم إنه failed، وأي طلب بعد كده ليه بيرد 410، والمُرسِل بيقول "the other device could not save X" | `tests/folder.rs` `a_file_that_cannot_be_named_fails_the_send` |
| Cancel وبعده Retry بسرعة: الرفع القديم يفضل شغال ومحدش يقدر يوقفه، والـ bubble تقول Cancelled والملفات ممكن تتبعت مرتين | `actions.rs` `run_send` / `cancel_transfer` / `send_again` | كل محاولة بتتعرف بالـ cancel flag بتاعها (`Arc::ptr_eq`)، و Retry بيستنى لحد ما المحاولة اللي اتلغت تخلص، والـ send اللي بعدها مش بيبدأ والمستقبِل لسه فاتح الـ session القديمة | `can_retry` و `send_again` و `send_only` |
| شيل favorite من نافذة Favorites مكانش بيوصل للسيرفر، فمع Quick Save على Favorites الجهاز يفضل يبعت من غير ما يتسأل | `actions.rs` `sync_quick_save` (task ماتت مع الـ row بتاعها) | `spawn_detached`، وكمان لتحديثات الجهاز والـ PIN والـ alias والمجلد | — |

### Medium

| المشكلة | التصليح |
|---|---|
| Cancel مش بيوقف الإرسال لو المستقبِل واقف مش بياخد، أو أثناء حساب الـ hash، أو أثناء قراية رد prepare-upload (ممكن تتعلّق 15 دقيقة) | فرع cancel في كل `select!`. رد prepare-upload بقى ليه حد 4 MiB ومهلة 30 ثانية (`read_answer`) |
| ملف مختلف بنفس الاسم والحجم (disk image أو database) كان بيكمّل على bytes الملف القديم | المُرسِل بيبعت آخر تعديل للملف (`glidesendModified`، و LocalSend بيتجاهله)، والملف المحفوظ بيتكمّل بس لو الوقت مطابق. اختبار `a_changed_file_starts_over` |
| طفي Receive مكانش بيقفل الاتصالات المفتوحة، فالمُرسِل يقدر يسأل ويبعت | الاتصالات بقت في `JoinSet` بتقفل مع `serve` |
| اتصالات جهاز خرج من الشبكة كانت بتمسك أماكنها على طول (16 لكل IP و 128 في الكل) | TCP keepalive (60 + 3×10 ثواني) و `header_read_timeout` 120 ثانية |
| المساحة الفاضية لنقل بيكمّل كانت بتحسب الـ bytes اللي موجودة أصلاً، فيرفض أو يسأل من غير داعي | `kept_bytes` بيطرحها، في السؤال وفي القبول |
| طلب بيكمّل كان بيحسب الملفات اللي وصلت قبل كده: يقول "Doesn't fit" غلط، ويسمح تشيل ملف وصل، و Accept يبعت ids مش في الطلب | الكارت والـ banner والرد بيحسبوا بس الملفات اللي لسه جاية (`asked_bytes`) |
| الملفات اللي المستقبِل رفضها كانت بتتبعت تاني في Retry من غير ما تبان | `begin_try` بياخد بس الملفات اللي لسه في الرسالة |
| LocalSend 1.17 وأقدم مكانش بيتشاف بالـ multicast، لأن الـ packet فيها `announce` و `announcement` مع بعض والـ alias رفضها كـ duplicate | حقلين منفصلين و `wants_answer()`، مع اختبار |
| أندرويد: لو Android رفض تشغيل خدمة النقل (التطبيق في الخلفية) مكانش بيتطلب تاني أبداً | `glideSendTransferServiceRunning` ويتطلب تاني كل 5 ثواني |
| أندرويد: الـ wake lock بيخلص بعد 30 دقيقة حتى لو النقل لسه شغال | بيتجدد كل دقيقة طول ما الـ bytes ماشية |
| أندرويد: Bold text، أو تغيير الـ SIM أو بلد الشبكة، أو keyboard كان بيعيد تشغيل التطبيق ويقطع النقل | `configChanges` كاملة |

### Low

- **جهاز بنوع مش معروف:** كان بيختفي، ودلوقتي بيتحسب desktop زي LocalSend.
- **الـ subnet scan:** كان بيصدّق الـ fingerprint اللي الـ host بيقوله. دلوقتي لازم يثبتها بطلب pinned (اختبار `a_scan_does_not_take_a_borrowed_fingerprint`).
- **الـ pinned client cache:** كان بيكبر من غير حد من أي announcement، ودلوقتي حده 64.
- **part اترد عليه والرد ضاع:** كان بيفشّل النقل بعد 5 مرات 409، ودلوقتي بيرد 200 ("موجود").
- **نقل بطيء (أقل من حوالي 1 MB/s):** رسالة من نفس الجهاز كانت ممكن تقفله، ودلوقتي الـ activity بتتحدث بالوقت كمان (`active_again`).
- **cancel ممكن يضيع:** كان في race مع `notify_waiters`، ودلوقتي `Notified::enable()` قبل ما يتقرى الـ flag.
- **مجموع أحجام الملفات:** كان ممكن يعمل overflow ويبان إن الطلب "يكفي"، ودلوقتي `checked_add` ويرد 400.
- **اختيار مجلد لطلب واحد:** كان ممكن يتمسح لو اتجمّع 64 اختيار، ودلوقتي بيتمسح بالوقت.
- **Web Share:** مكانش ليه حد، ودلوقتي 256 زيارة.
- **الأسماء:** الطويلة بتتقص لـ 200 byte مع الامتداد، و bidi controls و C1 بقت `_`.
- **CLI:** بقى ميتبعش links جوه المجلد، لأن link لمجلد فوقه بيكرر الملفات و link لـ `/` بيبعت الديسك كله.
- **مجلد أندرويد:**
  - rename فشل كان بيتحسب محفوظ، دلوقتي بيفشل ويمسح النسخة المؤقتة؛
  - مجلد من تحت Documents (root `home`) بقى بيظهر بمساره الصح.
- **"Send GlideSend" مرتين:** كان ممكن يشارك APK ناقص، ودلوقتي نسخة واحدة بس في المرة.
- **Share من Recents:** اتعرض تاني لما التطبيق اتفتح من Recents، ودلوقتي مش بيتاخد.
- **إعدادات الإرسال:** "Create checksums" و "Parallel uploads" مكانوش بيتحفظوا، ودلوقتي بيتحفظوا.
- **الإشعار:** كان بيوري المجلد العادي بدل المجلد اللي اتختار للطلب.
- **كود Fast Mode:** مكانش بيتقفل لما الجهاز يرجع (effect مش متابع حاجة).
- **سطور Connected/Disconnected:** كان ليها key مكرر لو جم في نفس الثانية.
- **send فشل لقلة المساحة:** الـ room القديمة كانت بتفضل بعد Retry.
- **`release.sh`:**
  - بيتأكد من مفاتيح التوقيع قبل ما يغيّر حاجة؛
  - بيرجّع رقم الإصدار لو الـ build فشل.
- **كود مش مستخدم اتشال:**
  - `io::remove_quietly`؛
  - `sha256_hex` بقى `lower_hex`، وبقى مكان واحد بدل 3 hex encoders.

---

## 2. لسه مفتوح (مش متصلّح)

| # | المشكلة | الخطورة | ليه متصلّحتش دلوقتي | المجهود |
|---|---|---|---|---|
| 1 | أول part لملف بيعمل `create` + `set_len` وهو ماسك `sessions.write()`. على FAT32/exFAT (SD قديم) `set_len` بيكتب أصفار، فكل النقل يقف ثواني | Medium-low | محتاج حالة لكل ملف بره الـ lock، وده جزء من refactor 4.1 | مع 4.1 |
| 2 | handler اتقفل بعد ما قرا الـ body (العميل قطع أثناء `finish` أو rename): الـ `InFlightPart` بيفضل، فالـ range يرد 409، و `has_running_upload` يفضل true لحد الـ reaper (60 ثانية) | Medium-low | الحل الصح RAII guard، وبرضه مع 4.1 | مع 4.1 |
| 3 | آخر part في النقل اترد عليه والرد ضاع والـ session خلصت واتشالت، فالـ retry ياخد 403 ويبان "Declined" مع إن الملف وصل | Low | محتاج نحتفظ بالـ sessions اللي خلصت شوية | 2 ساعة |
| 4 | قوائم `done` و `cut` من غير حد: مُرسِل مقبول بيبعت parts بحجم 1 byte بيعمل O(n²) | Low | محتاج حد أدنى لحجم الـ part أو merge | 1 ساعة |
| 5 | مفيش حد لعدد الطلبات المستنية رد من نفس الـ IP (لحد 16 prompt). LocalSend بيرد 409 | Low | قرار تصميم: نرد busy ولا نخليها تستنى؟ | 1 ساعة |
| 6 | `exists()` وبعدها `rename` ممكن يكتب فوق ملف عمله برنامج تاني في نفس اللحظة | Low | محتاج `renamex_np(RENAME_EXCL)` / `renameat2` لكل منصة | 2 ساعة |
| 7 | `FileWriter::abort` بيفضّي لحد 8 MiB قبل ما يرجع | Low | تأخير بسيط في الإلغاء | 1 ساعة |
| 8 | لو مجلد الحفظ هو الـ home: الأسماء اللي بتبدأ بنقطة و `Library/...` بتتقبل (يعني `.ssh/authorized_keys` لو مش موجود) | Low | محتاج يتقبل الطلب من المستخدم، وLocalSend بيعمل نفس الحاجة. نقرر: نزوّد `_` قبل أول نقطة؟ | 1 ساعة |
| 9 | أندرويد: file descriptor مفتوح لكل ملف متختار لحد ما يتبعت. مجلد فيه ~1000 ملف على أندرويد قديم ممكن يوصل لحد الـ 1024 | Low-medium | محتاج يفتح وقت الإرسال (نحتفظ بالـ URIs) | نص يوم |
| 10 | أندرويد: Share لنص أو لينك لـ GlideSend بيفتح التطبيق ومش بيعمل حاجة (`EXTRA_TEXT`) | Low | ميزة جديدة: يتحط كرسالة | 2 ساعة |
| 11 | أندرويد: `keep_only` و `usable` بيكلّموا الـ provider على الـ UI thread في أول render | Low | سريعة على التخزين الداخلي، وبطيئة بس على SD بطيء | 1 ساعة |
| 12 | `macos-bundle.sh` بيمسح `GlideSend.app` وهو شغال طول الـ build | Low | التطبيق الشغال بيكمّل من الذاكرة، وقفله الأول معناه يبقى مقفول طول الـ build | 15 دقيقة |

ملاحظة: الملف اللي اتحفظ ناقص من ملف اتغيّر بعد كده بيفضل لحد ما ساعته تخلص، لأنه مبقاش مطابق. ده مقصود.

---

## 3. كود مش مستخدم

**اتشال في 0.5.14:** `io::remove_quietly`، و `crypto::sha256_hex` بقى `lower_hex` واتشالت النسخ المكررة.

**ينفع يتشال (من غير ما يغيّر أي سلوك):**
- dependency `tracing` المباشرة في `glidesend-app` و `glidesend-cli`: الاتنين بيستخدموا `tracing_subscriber` بس.
- CSS محدش بيستخدمه: `.px-15` و `.ellipsis` و `.fade-in` و `.delay-200` و `.delay-500` و `.filled-field.multiline` و `.badges` (المستخدم `.row-badges` بس).
- `UploadProgressEvent::PreparingHashes`: بيتبعت ومحدش بيتعامل معاه، و `total_files` بتاعه بيحسب ملفات عندها hash أصلاً.
- `CAN_PICK_FOLDER` ثابت `true` على كل المنصات، فالـ checks اللي بتستخدمه مش بتغيّر حاجة.
- `HostEvent::Removed` و `HostEvent::Left` في `fastmode.rs`: بيتقروا ومحدش بيستخدمهم.
- R8 keep لـ `TransferForegroundService` و `SaveFolder` و `SaveFolder$Companion`: محدش بيوصل لهم باسمهم من JNI.
- `ensureNativeLoaded` بيجرّب "glidesend_app" و "dioxusmain" وبيفشلوا دايماً، والمكتبة اسمها `main`.
- حذف الـ local refs في `call_activity_strings`: الـ thread detach بيعمله أصلاً، فهو زيادة من غير ضرر.
- الـ SDK check في `FastModeHost.joinNow` مكرر من `join()`.

**موجود لهدف بس ممكن يتراجع:**
- `onTimeout` ورفع compileSdk لـ 35: مش بيعملوا حاجة لحد targetSdk 35، فيفضلوا عشان الترقية.
- `BoxedAsyncRead` و `FileSource::open_reader` و `GlideSendServer::cancel_active_session`: مستخدمين في الاختبارات بس.
- items عامة (`pub`) ومستخدمة بس جوه الـ crate، وينفع تبقى خاصة:
  - `GlideSendClient::http_for` و `GlideSendClient::cancel_session`؛
  - `crypto::ring_crypto_provider`؛
  - `discovery::is_mobile_data_interface`؛
  - `sanitize::split_stem_and_ext`؛
  - `folder::available_space`؛
  - `MAX_INCOMING_SESSIONS` و `LARGE_FILE_BYTES` و `SPLIT_MIN_BYTES` و `MAX_GLIDESEND_CONNECTIONS`؛
  - `missing_ranges` (re-export).
- كود أندرويد بس بيتبني على الماك كمان:
  - `move_to_gallery` و `GALLERY_DIR` و `is_media_file` و `free_path` و `model_label`؛
  - الـ batch receiver.
- `devpage::use_dev_page` بيتبني في debug بتاع أندرويد ومالوش استخدام هناك.

---

## 4. مقترحات refactor (بالأولوية)

### أولوية 1: بتقفل مشاكل مفتوحة

**4.1 حالة الملف في server.rs.** الملف دلوقتي مقسوم على 4 maps: `files` و `tokens` و `in_flight_temp_paths` و `parted`، ومربوطين ببعض بحيلة في `has_running_upload`.
- **التغيير:** map واحدة `file_id → {dto, token, state: Pending | Whole{temp} | Parted(..) | Done | Failed}`، ومعاها RAII guard لكل طلب رفع.
- **بيقفل:** المشكلتين 1 و 2 في القسم 2، وبيبسّط `cleanup_failed_upload_part` (بيتنادى من 4 أماكن).
- **المجهود:** يوم.

**4.2 مضخّة body واحدة في السيرفر.** الحلقتين في `handle_upload` و `receive_part` شبه متطابقتين: cancel، وحد الحجم، والكتابة، والـ activity، والـ progress.
- **التغيير:** `pump_body` واحدة.
- **المجهود:** نص يوم.

**4.3 دالة رفع واحدة في العميل.** `upload_file_part` و `upload_single_file_with_retry` بيكرروا الـ URL والـ stream والـ cancel، وبيختلفوا في سياسة الـ retry من غير قصد.
- **التغيير:** دالة واحدة بـ range اختياري، وسياسة الـ retry تبقى parameter.
- **المجهود:** نص يوم.

### أولوية 2: سهولة الشغل في الواجهة

**4.4 تقسيم `ui.rs`.** الملف 4195 سطر.
- **التغيير:** فولدر `ui/` بالشاشات:
  - shell؛
  - devices؛
  - fast؛
  - dialogs؛
  - chat؛
  - request؛
  - settings؛
  - format.
- **ونقل الـ side effects لـ `actions.rs`:**
  - `start_network_scan`؛
  - `toggle_web_share`؛
  - favorites و trust؛
  - مجلد الحفظ؛
  - `find_fast_mode_host`.
- **المجهود:** يوم.

**4.5 Component واحد للـ Dialog.** نفس الـ markup (scrim + dialog + title + actions) متكرر حوالي 12 مرة.
- **المجهود:** ساعتين.

**4.6 النصوص بلغتين.** في حوالي 40 بلوك `if is_ar { format!(..) } else { format!(..) }`.
- **التغيير:** helper بـ args. كمان `files_ar` ونسخها الأربعة تبقى واحدة، وده بيصلّح "3 ملف" في 4 أماكن.
- **في تكرار تاني يتجمع:**
  - جملة الطلب متكررة 3 مرات؛
  - labels نوع الجهاز مرتين؛
  - اختيارات Quick Save مرتين.
- **المجهود:** نص يوم.

**4.7 تكلفة الرسم.** كل component تقريباً بيقرا `AppState` كله، وساعات عشان `lang` بس. فكل progress event بيعيد رسم الـ shell و `DeviceList` و `ChatView`، و `ChatView` بينسخ قايمة ملفات كل bubble.
- **التغيير:** `lang` في context، و `use_memo` لكل component على اللي محتاجه بس.
- **الفايدة:** أوضح حاجة وقت نقل ملفات كتير.
- **المجهود:** نص يوم ليوم.

### أولوية 3: أندرويد و JNI

**4.8 `platform.rs` (1288 سطر).**
- **التغيير:** يتقسم `platform/android.rs` و `platform/desktop.rs`، و helper JNI واحد بدل 6 نسخ من "attach + call + clear exception".
- **المجهود:** نص يوم.

**4.9 الـ Activity في ملف Kotlin حقيقي.** دلوقتي حوالي 240 سطر Kotlin جوه string في الـ Python، وكل method مكتوبة في 3 أماكن: الـ string، وقايمة R8، والـ Rust.
- **التغيير:** `abstract class GlideSendActivity : WryActivity()` مع `@Keep`، والـ patch يبقى سطر واحد بيغيّر الـ superclass.
- **الفايدة:** قايمة R8 كلها تتشال.
- **المجهود:** نص يوم.

**4.10 callbacks بدل polling.** اختيار المجلد والـ share والكاميرا كلهم بيسألوا عن الإجابة كل 100ms عبر JNI.
- **التغيير:** native callback واحد بيرد على oneshot، زي `nativeOnFastModeEvent`.
- **المجهود:** نص يوم.

**4.11 تحويل path ↔ docId مكتوب مرتين** (`FolderOpener.kt` و `SaveFolder.kt`).
- **التغيير:** helper واحد.
- **المجهود:** ساعة.

### أولوية 4: تنضيف صغير

- `CancellationToken` في العميل بدل ما يسأل الـ `AtomicBool` كل 200ms (ساعتين).
- `handle_prepare_upload` (حوالي 240 سطر) يتقسم: auth/admit، و decide، و folder، و build session، و resume (نص يوم).
- `unfinished` و `stopped` و `folder_for` يبقوا store واحد (نص يوم).
- HTML بتاع الـ web portal في `include_str!` (ساعة).
- 3 constructors لـ `PeerDevice` من DTOs متشابهة: `#[serde(flatten)]` (ساعة).
- `send_files` (250 سطر): تخطيط الـ jobs يبقى دالة pure ليها اختبار، لأن `missing_ranges` ملهاش اختبار مباشر (ساعتين).

**المجموع التقريبي:** أولوية 1 حوالي يومين، أولوية 2 حوالي يومين ونص، أولوية 3 حوالي يوم ونص.
