// Google's IMA SDK, with which players show advertising before and in films. The interface is the one that Google
// documents. Every request is answered with a list of ads that is over as soon as it starts, and the film goes on.
if (!(W.google && W.google.ima && W.google.ima.VERSION)) {
  const type = (C, l) => Object.assign(C, { Type: l });
  // Classes that only keep what is set: `getLocale()` and `setLocale()`.
  const keeps = (l, more) => { const C = class { constructor() { this._v = { ...l }; } }; for (const k of Object.keys(l)) { C.prototype['get' + k] = function () { return this._v[k]; }; C.prototype['is' + k] = C.prototype['get' + k]; C.prototype['set' + k] = function (v) { this._v[k] = v; }; } return Object.assign(C, more); };
  class Target {
    constructor() { Object.defineProperty(this, '_l', { value: new Map() }); }
    addEventListener(types, f, options, scope) { for (const t of [].concat(types)) { if (!this._l.has(t)) this._l.set(t, []); this._l.get(t).push([f, scope || (options && typeof options === 'object' && !('capture' in options) ? options : W)]); } }
    removeEventListener(types, f) { for (const t of [].concat(types)) this._l.set(t, (this._l.get(t) || []).filter(x => x[0] !== f)); }
    _tell(e) { for (const [f, me] of [...this._l.get(e.type) || []]) try { if (typeof f === 'function') f.call(me, e); else f.handleEvent(e); } catch (x) { console.error(x); } }
  }
  const pod = { getAdPosition: () => 1, getIsBumper: () => false, getMaxDuration: () => -1, getPodIndex: () => 0, getTimeOffset: () => 0, getTotalAds: () => 1 };
  const texts = ['AdId', 'AdSystem', 'AdvertiserName', 'ApiFramework', 'ContentType', 'CreativeAdId', 'CreativeId', 'DealId', 'Description', 'SurveyUrl', 'Title', 'TraffickingParametersString', 'UniversalAdIdRegistry', 'UniversalAdIdValue'], numbers = ['Duration', 'Height', 'Width', 'VastMediaBitrate', 'VastMediaHeight', 'VastMediaWidth'];
  class Ad { }
  Object.assign(Ad.prototype, { getAdPodInfo: () => pod, getCompanionAds: () => [], getMediaUrl: () => null, getMinSuggestedDuration: () => -2, getSkipTimeOffset: () => -1, getTraffickingParameters: () => ({}), getUiElements: () => [], getUniversalAdIds: () => [], getWrapperAdIds: () => [], getWrapperAdSystems: () => [], getWrapperCreativeIds: () => [], isLinear: () => true, isSkippable: () => true, isUiDisabled: () => false });
  for (const k of texts) Ad.prototype['get' + k] = () => ''; for (const k of numbers) Ad.prototype['get' + k] = () => 0;
  const ad = new Ad();
  class AdError {
    constructor(type, code, vast, message, context) { Object.assign(this, { _t: type, _c: code, _v: vast, _m: message || '', _x: context }); }
    getErrorCode() { return this._c; } getInnerError() { return null; } getMessage() { return this._m; } getType() { return this._t; } getVastErrorCode() { return this._v; } toString() { return `AdError ${this._c}: ${this._m}`; }
  }
  type(AdError, { AD_LOAD: 'adLoadError', AD_PLAY: 'adPlayError' });
  AdError.ErrorCode = { ADS_REQUEST_NETWORK_ERROR: 1012, AUTOPLAY_DISALLOWED: 1205, COMPANION_REQUIRED_ERROR: 602, COMPANION_AD_LOADING_FAILED: 603, FAILED_TO_REQUEST_ADS: 1005, INVALID_ADX_EXTENSION: 1105, INVALID_ARGUMENTS: 1101, NONLINEAR_DIMENSIONS_ERROR: 501, OVERLAY_AD_LOADING_FAILED: 502, OVERLAY_AD_PLAYING_FAILED: 500, STREAM_INITIALIZATION_FAILED: 1020, UNKNOWN_AD_RESPONSE: 1010, UNKNOWN_ERROR: 900, UNSUPPORTED_LOCALE: 1011, VAST_ASSET_NOT_FOUND: 1007, VAST_EMPTY_RESPONSE: 1009, VAST_LINEAR_ASSET_MISMATCH: 403, VAST_LOAD_TIMEOUT: 301, VAST_MALFORMED_RESPONSE: 100, VAST_MEDIA_LOAD_TIMEOUT: 402, VAST_NO_ADS_AFTER_WRAPPER: 303, VAST_NONLINEAR_ASSET_MISMATCH: 503, VAST_PROBLEM_DISPLAYING_MEDIA_FILE: 405, VAST_SCHEMA_VALIDATION_ERROR: 101, VAST_TOO_MANY_REDIRECTS: 302, VAST_TRAFFICKING_ERROR: 200, VAST_UNEXPECTED_DURATION_ERROR: 202, VAST_UNEXPECTED_LINEARITY: 201, VAST_UNSUPPORTED_VERSION: 102, VAST_WRAPPER_ERROR: 300, VIDEO_PLAY_ERROR: 400, VPAID_ERROR: 901 };
  class AdEvent { constructor(t) { this.type = t; } getAd() { return ad; } getAdData() { return {}; } stopPropagation() { } preventDefault() { } }
  type(AdEvent, { AD_BREAK_FETCH_ERROR: 'adBreakFetchError', AD_BREAK_READY: 'adBreakReady', AD_BUFFERING: 'adBuffering', AD_CAN_PLAY: 'adCanPlay', AD_METADATA: 'adMetadata', AD_PROGRESS: 'adProgress', ALL_ADS_COMPLETED: 'allAdsCompleted', CLICK: 'click', COMPLETE: 'complete', CONTENT_PAUSE_REQUESTED: 'contentPauseRequested', CONTENT_RESUME_REQUESTED: 'contentResumeRequested', DURATION_CHANGE: 'durationChange', EXPANDED_CHANGED: 'expandedChanged', FIRST_QUARTILE: 'firstQuartile', IMPRESSION: 'impression', INTERACTION: 'interaction', LINEAR_CHANGE: 'linearChange', LINEAR_CHANGED: 'linearChanged', LOADED: 'loaded', LOG: 'log', MIDPOINT: 'midpoint', PAUSED: 'pause', RESUMED: 'resume', SKIPPABLE_STATE_CHANGED: 'skippableStateChanged', SKIPPED: 'skip', STARTED: 'start', THIRD_QUARTILE: 'thirdQuartile', USER_CLOSE: 'userClose', VIDEO_CLICKED: 'videoClicked', VIDEO_ICON_CLICKED: 'videoIconClicked', VIEWABLE_IMPRESSION: 'viewable_impression', VOLUME_CHANGED: 'volumeChange', VOLUME_MUTED: 'mute' });
  class AdErrorEvent { constructor(e, context) { this.type = 'adError'; this._e = e; this._x = context || {}; } getError() { return this._e; } getUserRequestContext() { return this._x; } }
  type(AdErrorEvent, { AD_ERROR: 'adError' });
  class AdsManager extends Target {
    constructor() { super(); this._v = 1; }
    init() { } start() { if (this._on) return; this._on = true; const T = AdEvent.Type; setTimeout(() => { for (const t of [T.LOADED, T.CONTENT_PAUSE_REQUESTED, T.STARTED, T.IMPRESSION, T.FIRST_QUARTILE, T.MIDPOINT, T.THIRD_QUARTILE, T.COMPLETE, T.CONTENT_RESUME_REQUESTED, T.ALL_ADS_COMPLETED]) if (!this._over) this._tell(new AdEvent(t)); }, 1); }
    destroy() { this._over = true; } getAdSkippableState() { return false; } getCuePoints() { return []; } getAdCuePoints() { return []; } getCurrentAd() { return ad; } getRemainingTime() { return 0; } getVolume() { return this._v; } setVolume(v) { this._v = v; } isCustomClickTrackingUsed() { return false; } isCustomPlaybackUsed() { return false; }
  }
  for (const k of ['clicked', 'collapse', 'configureAdsManager', 'discardAdBreak', 'expand', 'focus', 'pause', 'requestNextAdBreak', 'resize', 'resume', 'skip', 'stop', 'updateAdsRenderingSettings', 'initialize', 'dispatchEvent']) AdsManager.prototype[k] = none;
  class AdsManagerLoadedEvent { constructor(m, context) { this.type = 'adsManagerLoaded'; this._m = m; this._x = context || {}; } getAdsManager() { return this._m; } getUserRequestContext() { return this._x; } }
  type(AdsManagerLoadedEvent, { ADS_MANAGER_LOADED: 'adsManagerLoaded' });
  const ImaSdkSettings = keeps({ AutoPlayAdBreaks: true, CompanionBackfill: 'always', CookiesEnabled: true, DisableCustomPlaybackForIOS10Plus: false, DisableFlashAds: true, FeatureFlags: {}, Locale: '', NumRedirects: 4, PlayerType: '', PlayerVersion: '', Ppid: '', SessionId: '', VpaidAllowed: false, VpaidMode: 0, UniversalAdConsent: null }, { CompanionBackfillMode: { ALWAYS: 'always', ON_MASTER_AD: 'on_master_ad' }, VpaidMode: { DISABLED: 0, ENABLED: 1, INSECURE: 2 } });
  const settings = new ImaSdkSettings();
  class AdsLoader extends Target {
    contentComplete() { } destroy() { } getSettings() { return settings; } getVersion() { return ima.VERSION; }
    requestAds(request, context) { setTimeout(() => this._tell(new AdsManagerLoadedEvent(new AdsManager(), context)), 1); }
  }
  class AdDisplayContainer { constructor(e) { if (e && e.nodeType === 1) e.appendChild(document.createElement('div')); } destroy() { } initialize() { } }
  class AdsRequest { constructor() { this.adTagUrl = ''; } setAdWillAutoPlay() { } setAdWillPlayMuted() { } setContinuousPlayback() { } }
  const ima = {
    AdDisplayContainer, AdError, AdErrorEvent, AdEvent, AdsLoader, AdsManager, AdsManagerLoadedEvent, AdsRequest, Ad, ImaSdkSettings, settings, VERSION: '3.700.0',
    AdCuePoints: class { getCuePoints() { return []; } }, AdPodInfo: class { }, AdProgressData: class { }, UniversalAdIdInfo: class { getAdIdRegistry() { return ''; } getAdIdValue() { return ''; } },
    AdsRenderingSettings: class { }, CompanionAd: class { getAdSlotId() { return ''; } getContent() { return ''; } getContentType() { return ''; } getHeight() { return 1; } getWidth() { return 1; } },
    CompanionAdSelectionSettings: Object.assign(class { }, { CreativeType: { ALL: 'All', FLASH: 'Flash', IMAGE: 'Image' }, ResourceType: { ALL: 'All', HTML: 'Html', IFRAME: 'IFrame', STATIC: 'Static' }, SizeCriteria: { IGNORE: 'IgnoreSize', SELECT_EXACT_MATCH: 'SelectExactMatch', SELECT_NEAR_MATCH: 'SelectNearMatch', SELECT_FLUID: 'SelectFluid' } }),
    OmidAccessMode: { DOMAIN: 'domain', FULL: 'full', LIMITED: 'limited' }, OmidVerificationVendor: { OTHER: 1, GOOGLE: 9 }, UiElements: { AD_ATTRIBUTION: 'adAttribution', COUNTDOWN: 'countdown' }, ViewMode: { FULLSCREEN: 'fullscreen', NORMAL: 'normal' },
    secureSignals: { clearAllCache: none },
  };
  W.google = W.google || {}; W.google.ima = Object.assign(ima, W.google.ima);
}
