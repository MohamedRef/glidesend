(function () {
  "use strict";
  var catalog = /* CATALOG */ {};
  var tag = (navigator.language || "en").split(/[.@]/)[0].replace(/_/g, "-").toLowerCase();
  var language = tag.split("-")[0];
  if (tag !== "ar" && !Object.prototype.hasOwnProperty.call(catalog, tag)) {
    if (language === "zh") {
      tag = /-hk$/.test(tag) ? "zh-hk" : /-(hant|tw|mo)(-|$)/.test(tag) ? "zh-tw" : "zh-cn";
    } else if (language === "sr") {
      tag = /-latn(-|$)/.test(tag) ? "sr" : "sr-cyrl";
    } else if (language === "pt" && /-br$/.test(tag)) {
      tag = "pt-br";
    } else {
      var defaults = { es: "es-es", fil: "fil-ph", tl: "fil-ph", pt: "pt-pt", iw: "he" };
      tag = defaults[language] || language;
    }
  }
  if (tag !== "ar" && !Object.prototype.hasOwnProperty.call(catalog, tag)) tag = "en";
  if (tag === "ar" || ["fa", "he", "ur"].indexOf(tag) >= 0) {
    document.documentElement.dir = "rtl";
  }
  document.documentElement.lang = tag;
  var translations = catalog[tag] || {};
  window.glideSendText = function (ar, en) {
    return tag === "ar" ? ar : (Object.prototype.hasOwnProperty.call(translations, en) ? translations[en] : en);
  };
})();
