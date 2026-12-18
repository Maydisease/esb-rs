// Chrome 80+ compatible esbuild `<runtime>` helpers for the esb-rs Browser Playground.
var __create = Object.create;
var __freeze = Object.freeze;
var __defProp = Object.defineProperty;
var __defProps = Object.defineProperties;
var __getOwnPropDesc = Object.getOwnPropertyDescriptor;
var __getOwnPropDescs = Object.getOwnPropertyDescriptors;
var __getOwnPropNames = Object.getOwnPropertyNames;
var __getOwnPropSymbols = Object.getOwnPropertySymbols;
var __getProtoOf = Object.getPrototypeOf;
var __hasOwnProp = Object.prototype.hasOwnProperty;
var __propIsEnum = Object.prototype.propertyIsEnumerable;
var __reflectGet = Reflect.get;
var __reflectSet = Reflect.set;

var __knownSymbol = function (name, symbol) {
  return (symbol = Symbol[name]) ? symbol : Symbol.for("Symbol." + name);
};
var __typeError = function (msg) {
  throw TypeError(msg);
};

export var __pow = Math.pow;

var __defNormalProp = function (obj, key, value) {
  return key in obj
    ? __defProp(obj, key, { enumerable: true, configurable: true, writable: true, value: value })
    : (obj[key] = value);
};

export var __spreadValues = function (a, b) {
  b = b || {};
  for (var prop in b) {
    if (__hasOwnProp.call(b, prop)) __defNormalProp(a, prop, b[prop]);
  }
  if (__getOwnPropSymbols) {
    var syms = __getOwnPropSymbols(b);
    for (var i = 0; i < syms.length; i++) {
      var s = syms[i];
      if (__propIsEnum.call(b, s)) __defNormalProp(a, s, b[s]);
    }
  }
  return a;
};

export var __spreadProps = function (a, b) {
  return __defProps(a, __getOwnPropDescs(b));
};

export var __name = function (target, value) {
  return __defProp(target, "name", { value: value, configurable: true });
};

export var __restKey = function (key) {
  return typeof key === "symbol" ? key : key + "";
};

export var __objRest = function (source, exclude) {
  var target = {};
  for (var prop in source) {
    if (__hasOwnProp.call(source, prop) && exclude.indexOf(prop) < 0) {
      target[prop] = source[prop];
    }
  }
  if (source != null && __getOwnPropSymbols) {
    var syms = __getOwnPropSymbols(source);
    for (var i = 0; i < syms.length; i++) {
      var s = syms[i];
      if (exclude.indexOf(s) < 0 && __propIsEnum.call(source, s)) {
        target[s] = source[s];
      }
    }
  }
  return target;
};

export var __publicField = function (obj, key, value) {
  return __defNormalProp(obj, typeof key !== "symbol" ? key + "" : key, value);
};

var __accessCheck = function (obj, member, msg) {
  return member.has(obj) || __typeError("Cannot " + msg);
};

export var __privateIn = function (member, obj) {
  return Object(obj) !== obj
    ? __typeError('Cannot use the "in" operator on this value')
    : member.has(obj);
};

export var __privateGet = function (obj, member, getter) {
  __accessCheck(obj, member, "read from private field");
  return getter ? getter.call(obj) : member.get(obj);
};

export var __privateAdd = function (obj, member, value) {
  return member.has(obj)
    ? __typeError("Cannot add the same private member more than once")
    : member instanceof WeakSet
      ? member.add(obj)
      : member.set(obj, value);
};

export var __privateSet = function (obj, member, value, setter) {
  __accessCheck(obj, member, "write to private field");
  if (setter) setter.call(obj, value);
  else member.set(obj, value);
  return value;
};

export var __privateMethod = function (obj, member, method) {
  __accessCheck(obj, member, "access private method");
  return method;
};

export var __earlyAccess = function (name) {
  throw ReferenceError('Cannot access "' + name + '" before initialization');
};

export var __privateWrapper = function (obj, member, setter, getter) {
  return {
    set _(value) {
      __privateSet(obj, member, value, setter);
    },
    get _() {
      return __privateGet(obj, member, getter);
    },
  };
};

export var __superGet = function (cls, obj, key) {
  return __reflectGet(__getProtoOf(cls), key, obj);
};

export var __superSet = function (cls, obj, key, val) {
  __reflectSet(__getProtoOf(cls), key, val, obj);
  return val;
};

export var __superWrapper = function (cls, obj, key) {
  return {
    get _() {
      return __superGet(cls, obj, key);
    },
    set _(val) {
      __superSet(cls, obj, key, val);
    },
  };
};

export var __decorateClass = function (decorators, target, key, kind) {
  var result = kind > 1 ? void 0 : kind ? __getOwnPropDesc(target, key) : target;
  for (var i = decorators.length - 1, decorator; i >= 0; i--) {
    if ((decorator = decorators[i])) {
      result = (kind ? decorator(target, key, result) : decorator(result)) || result;
    }
  }
  if (kind && result) __defProp(target, key, result);
  return result;
};

export var __decorateParam = function (index, decorator) {
  return function (target, key) {
    return decorator(target, key, index);
  };
};

export var __template = function (cooked, raw) {
  return __freeze(__defProp(cooked, "raw", { value: __freeze(raw || cooked.slice()) }));
};

export var __async = function (__this, __arguments, generator) {
  return new Promise(function (resolve, reject) {
    var fulfilled = function (value) {
      try {
        step(generator.next(value));
      } catch (e) {
        reject(e);
      }
    };
    var rejected = function (value) {
      try {
        step(generator.throw(value));
      } catch (e) {
        reject(e);
      }
    };
    var step = function (x) {
      return x.done ? resolve(x.value) : Promise.resolve(x.value).then(fulfilled, rejected);
    };
    step((generator = generator.apply(__this, __arguments)).next());
  });
};

export var __await = function (promise, isYieldStar) {
  this[0] = promise;
  this[1] = isYieldStar;
};

export var __forAwait = function (obj) {
  var it = obj[__knownSymbol("asyncIterator")];
  if (it) return it.call(obj);
  obj = obj[__knownSymbol("iterator")]();
  var wrapped = {};
  var method = function (key) {
    var fn = obj[key];
    if (fn) {
      wrapped[key] = function (arg) {
        return new Promise(function (yes, no) {
          var res = fn.call(obj, arg);
          var done = res.done;
          Promise.resolve(res.value).then(function (value) {
            yes({ value: value, done: done });
          }, no);
        });
      };
    }
  };
  method("next");
  method("return");
  return wrapped;
};

export var __export = function (target, all) {
  for (var name in all) {
    __defProp(target, name, { get: all[name], enumerable: true });
  }
};

export var __toESM = function (mod, isNodeMode) {
  var target = mod != null ? __create(__getProtoOf(mod)) : {};
  if (isNodeMode || !mod || !mod.__esModule) {
    __defProp(target, "default", { value: mod, enumerable: true });
  }
  if (mod && (typeof mod === "object" || typeof mod === "function")) {
    var keys = __getOwnPropNames(mod);
    for (var i = 0; i < keys.length; i++) {
      var k = keys[i];
      if (!__hasOwnProp.call(target, k) && k !== "default") {
        (function (key) {
          var desc = __getOwnPropDesc(mod, key);
          __defProp(target, key, {
            get: function () {
              return mod[key];
            },
            enumerable: !desc || desc.enumerable,
          });
        })(k);
      }
    }
  }
  return target;
};
