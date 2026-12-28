[English](troubleshoot.md) | [العربية](troubleshoot.ar.md)

# استكشاف الأخطاء

- **إجراء غير ظاهر:** أداته غير مثبتة. شغّل `kawaro doctor`.
- **ويندوز يعرض رسالة Windows protected your PC عند التشغيل:** البناء موقّع بشهادة اختبار ذاتية غير موثوقة. [تحقق من الملف](site:download#verify) ثم اختر More info ثم Run anyway.
- **تفتح الخلية ولا تستجيب للوحة المفاتيح (GNOME وKDE):** لم تكتمل اختبارات التركيز على أجهزة حقيقية. بلّغنا مع اسم سطح المكتب وإصداره.
- **لا شيء يحدث عند النقر الأيمن:** شغّل `kawaro ping`. وإن لم تردّ الخدمة فشغّل `kawaro daemon` وأعد المحاولة.
- **بند كوارو غائب من القائمة:** الحزم تغطي Dolphin وNautilus وNemo، و`./scripts/install.sh` يغطي Thunar أيضاً. أعد التثبيت ثم أعد فتح مدير الملفات.
- **التحديثات:** اضبط `update_check = false` لإيقاف الفحص اليومي ([الإعدادات](settings.ar.md)).

بلّغ عن المشكلة على [GitHub](https://github.com/M7MMAD-OMAR/kawaro/issues).
