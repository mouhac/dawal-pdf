import 'dart:typed_data';

import '../src/rust/api/document.dart';

/// Cache LRU des pages rendues par Rust, avec dédoublonnage des rendus en cours.
///
/// La clé combine l'index de page et l'échelle (arrondie) : changer de zoom
/// déclenche un nouveau rendu net, revenir sur une page déjà vue est instantané.
class PageImageCache {
  PageImageCache(this.document, {this.maxEntries = 48});

  final DawalDocument document;
  final int maxEntries;

  final _images = <String, Uint8List>{}; // Map Dart = ordre d'insertion conservé
  final _pending = <String, Future<Uint8List>>{};

  /// Arrondit l'échelle au quart pour limiter le nombre de rendus distincts.
  static double quantize(double scale) => (scale * 4).ceilToDouble() / 4;

  Uint8List? peek(int index, double scale) {
    final key = _key(index, scale);
    final img = _images.remove(key);
    if (img != null) _images[key] = img; // remonte en tête (récemment utilisé)
    return img;
  }

  Future<Uint8List> page(int index, double scale) {
    final key = _key(index, scale);
    final hit = peek(index, scale);
    if (hit != null) return Future.value(hit);
    return _pending.putIfAbsent(key, () async {
      try {
        final r = await document.renderPage(index: index, scale: scale);
        _store(key, r.png);
        return r.png;
      } finally {
        _pending.remove(key);
      }
    });
  }

  Uint8List? peekThumbnail(int index, int maxWidth) => _images['t$index@$maxWidth'];

  Future<Uint8List> thumbnail(int index, int maxWidth) {
    final key = 't$index@$maxWidth';
    final hit = _images[key];
    if (hit != null) return Future.value(hit);
    return _pending.putIfAbsent(key, () async {
      try {
        final r = await document.renderThumbnail(index: index, maxWidth: maxWidth);
        _store(key, r.png);
        return r.png;
      } finally {
        _pending.remove(key);
      }
    });
  }

  String _key(int index, double scale) => 'p$index@${quantize(scale)}';

  void _store(String key, Uint8List png) {
    _images[key] = png;
    while (_images.length > maxEntries) {
      _images.remove(_images.keys.first);
    }
  }
}
