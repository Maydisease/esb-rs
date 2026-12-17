//! Port of esbuild's "internal/css_parser/css_decls_transform.go".

use arena::{Alloc, Vec};
use css_ast::{tokens_are_comma_separated, Token, WHITESPACE_AFTER, WHITESPACE_BEFORE};
use css_lexer::{TFunction, TNumber, TPercentage};
use go_std::{strings::to_lower, utf8::to_string_like_go};

use crate::css_parser::{shift_dot, Parser};

fn turn_percent_into_number_if_shorter<'a>(alloc: Alloc<'a>, t: &mut Token<'a>) {
    if t.kind == TPercentage {
        if let Some(shifted) = shift_dot(alloc, t.percentage_value(), -2) {
            if shifted.len() < t.text.len() {
                t.kind = TNumber;
                t.text = shifted;
            }
        }
    }
}

impl<'a> Parser<'a, '_> {
    // https://www.w3.org/TR/css-transforms-1/#two-d-transform-functions
    // https://drafts.csswg.org/css-transforms-2/#transform-functions
    pub(crate) fn mangle_transforms(&self, mut tokens: Vec<'a, Token<'a>>) -> Vec<'a, Token<'a>> {
        for token in tokens.iter_mut() {
            if token.kind == TFunction {
                if let Some(args) = token.children.as_deref_mut() {
                    if tokens_are_comma_separated(args) {
                        let n = args.len();

                        match to_lower(&to_string_like_go(token.text)).as_str() {
                            ////////////////////////////////////////////////////////////////////////////////
                            // 2D transforms
                            "matrix" => {
                                // specifies a 2D transformation in the form of a transformation
                                // matrix of the six values a, b, c, d, e, f.
                                if n == 11 {
                                    // | a c 0 e |
                                    // | b d 0 f |
                                    // | 0 0 1 0 |
                                    // | 0 0 0 1 |
                                    let (a, b, c, d, e, f) =
                                        (&args[0], &args[2], &args[4], &args[6], &args[8], &args[10]);
                                    if b.is_zero() && c.is_zero() && e.is_zero() && f.is_zero() {
                                        // | a 0 0 0 |
                                        // | 0 d 0 0 |
                                        // | 0 0 1 0 |
                                        // | 0 0 0 1 |
                                        if a.equal_ignoring_whitespace(d) {
                                            // "matrix(a, 0, 0, a, 0, 0)" => "scale(a)"
                                            token.text = b"scale";
                                            args.truncate(1);
                                        } else if d.is_one() {
                                            // "matrix(a, 0, 0, 1, 0, 0)" => "scaleX(a)"
                                            token.text = b"scaleX";
                                            args.truncate(1);
                                        } else if a.is_one() {
                                            // "matrix(1, 0, 0, d, 0, 0)" => "scaleY(d)"
                                            token.text = b"scaleY";
                                            args.swap(0, 6);
                                            args.truncate(1);
                                        } else {
                                            // "matrix(a, 0, 0, d, 0, 0)" => "scale(a, d)"
                                            token.text = b"scale";
                                            args.swap(2, 6);
                                            args.truncate(3);
                                        }

                                        // Note: A "matrix" cannot be directly converted into a "translate"
                                        // because "translate" requires units while "matrix" requires no
                                        // units. I'm not sure exactly what the semantics are so I'm not
                                        // sure if you can just add "px" or not. Even if that did work,
                                        // you still couldn't substitute values containing "var()" since
                                        // units would still not be substituted in that case.
                                    }
                                }
                            }

                            "translate" => {
                                // specifies a 2D translation by the vector [tx, ty], where tx is the
                                // first translation-value parameter and ty is the optional second
                                // translation-value parameter. If <ty> is not provided, ty has zero
                                // as a value.
                                if n == 1 {
                                    args[0].turn_length_or_percentage_into_number_if_zero();
                                } else if n == 3 {
                                    args[0].turn_length_or_percentage_into_number_if_zero();
                                    args[2].turn_length_or_percentage_into_number_if_zero();
                                    if args[2].is_zero() {
                                        // "translate(tx, 0)" => "translate(tx)"
                                        args.truncate(1);
                                    } else if args[0].is_zero() {
                                        // "translate(0, ty)" => "translateY(ty)"
                                        token.text = b"translateY";
                                        args.swap(0, 2);
                                        args.truncate(1);
                                    }
                                }
                            }

                            "translatex" => {
                                // specifies a translation by the given amount in the X direction.
                                if n == 1 {
                                    // "translateX(tx)" => "translate(tx)"
                                    token.text = b"translate";
                                    args[0].turn_length_or_percentage_into_number_if_zero();
                                }
                            }

                            "translatey" => {
                                // specifies a translation by the given amount in the Y direction.
                                if n == 1 {
                                    args[0].turn_length_or_percentage_into_number_if_zero();
                                }
                            }

                            "scale" => {
                                // specifies a 2D scale operation by the [sx,sy] scaling vector
                                // described by the 2 parameters. If the second parameter is not
                                // provided, it takes a value equal to the first. For example,
                                // scale(1, 1) would leave an element unchanged, while scale(2, 2)
                                // would cause it to appear twice as long in both the X and Y axes,
                                // or four times its typical geometric size.
                                if n == 1 {
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[0]);
                                } else if n == 3 {
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[0]);
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[2]);
                                    if args[0].equal_ignoring_whitespace(&args[2]) {
                                        // "scale(s, s)" => "scale(s)"
                                        args.truncate(1);
                                    } else if args[2].is_one() {
                                        // "scale(s, 1)" => "scaleX(s)"
                                        token.text = b"scaleX";
                                        args.truncate(1);
                                    } else if args[0].is_one() {
                                        // "scale(1, s)" => "scaleY(s)"
                                        token.text = b"scaleY";
                                        args.swap(0, 2);
                                        args.truncate(1);
                                    }
                                }
                            }

                            "scalex" => {
                                // specifies a 2D scale operation using the [sx,1] scaling vector,
                                // where sx is given as the parameter.
                                if n == 1 {
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[0]);
                                }
                            }

                            "scaley" => {
                                // specifies a 2D scale operation using the [1,sy] scaling vector,
                                // where sy is given as the parameter.
                                if n == 1 {
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[0]);
                                }
                            }

                            "rotate" => {
                                // specifies a 2D rotation by the angle specified in the parameter
                                // about the origin of the element, as defined by the
                                // transform-origin property. For example, rotate(90deg) would
                                // cause elements to appear rotated one-quarter of a turn in the
                                // clockwise direction.
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            // Note: This is considered a 2D transform even though it's specified
                            // in terms of a 3D transform because it doesn't trigger Safari's 3D
                            // transform bugs.
                            "rotatez" => {
                                // same as rotate3d(0, 0, 1, <angle>), which is a 3d transform
                                // equivalent to the 2d transform rotate(<angle>).
                                if n == 1 {
                                    // "rotateZ(angle)" => "rotate(angle)"
                                    token.text = b"rotate";
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            "skew" => {
                                // specifies a 2D skew by [ax,ay] for X and Y. If the second
                                // parameter is not provided, it has a zero value.
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                } else if n == 3 {
                                    args[0].turn_length_into_number_if_zero();
                                    args[2].turn_length_into_number_if_zero();
                                    if args[2].is_zero() {
                                        // "skew(ax, 0)" => "skew(ax)"
                                        args.truncate(1);
                                    }
                                }
                            }

                            "skewx" => {
                                // specifies a 2D skew transformation along the X axis by the given
                                // angle.
                                if n == 1 {
                                    // "skewX(ax)" => "skew(ax)"
                                    token.text = b"skew";
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            "skewy" => {
                                // specifies a 2D skew transformation along the Y axis by the given
                                // angle.
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            ////////////////////////////////////////////////////////////////////////////////
                            // 3D transforms

                            // Note: Safari has a bug where 3D transforms render differently than
                            // other transforms. This means we should not minify a 3D transform
                            // into a 2D transform or it will cause a rendering difference in
                            // Safari.
                            "matrix3d" => {
                                // specifies a 3D transformation as a 4x4 homogeneous matrix of 16
                                // values in column-major order.
                                if n == 31 {
                                    // | m0 m4 m8  m12 |
                                    // | m1 m5 m9  m13 |
                                    // | m2 m6 m10 m14 |
                                    // | m3 m7 m11 m15 |
                                    let mut mask = 0u32;
                                    for i in 0..16 {
                                        let arg = &args[i * 2];
                                        if arg.is_zero() {
                                            mask |= 1 << i;
                                        } else if arg.is_one() {
                                            mask |= (1 << 16) << i;
                                        }
                                    }
                                    const ONLY_SCALE: u32 = 0b1000_0000_0000_0000_0111_1011_1101_1110;
                                    if (mask & ONLY_SCALE) == ONLY_SCALE {
                                        // | m0 0  0   0 |
                                        // | 0  m5 0   0 |
                                        // | 0  0  m10 0 |
                                        // | 0  0  0   1 |
                                        if args[0].is_one() && args[10].is_one() {
                                            token.text = b"scaleZ";
                                            args.swap(0, 20);
                                            args.truncate(1);
                                        } else {
                                            token.text = b"scale3d";
                                            args.swap(2, 10);
                                            args.swap(3, 11);
                                            args.swap(4, 20);
                                            args.truncate(5);
                                        }
                                    }

                                    // Note: A "matrix3d" cannot be directly converted into a "translate3d"
                                    // because "translate3d" requires units while "matrix3d" requires no
                                    // units. I'm not sure exactly what the semantics are so I'm not
                                    // sure if you can just add "px" or not. Even if that did work,
                                    // you still couldn't substitute values containing "var()" since
                                    // units would still not be substituted in that case.
                                }
                            }

                            "translate3d" => {
                                // specifies a 3D translation by the vector [tx,ty,tz], with tx,
                                // ty and tz being the first, second and third translation-value
                                // parameters respectively.
                                if n == 5 {
                                    args[0].turn_length_or_percentage_into_number_if_zero();
                                    args[2].turn_length_or_percentage_into_number_if_zero();
                                    args[4].turn_length_into_number_if_zero();
                                    if args[0].is_zero() && args[2].is_zero() {
                                        // "translate3d(0, 0, tz)" => "translateZ(tz)"
                                        token.text = b"translateZ";
                                        args.swap(0, 4);
                                        args.truncate(1);
                                    }
                                }
                            }

                            "translatez" => {
                                // specifies a 3D translation by the vector [0,0,tz] with the given
                                // amount in the Z direction.
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            "scale3d" => {
                                // specifies a 3D scale operation by the [sx,sy,sz] scaling vector
                                // described by the 3 parameters.
                                if n == 5 {
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[0]);
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[2]);
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[4]);
                                    if args[0].is_one() && args[2].is_one() {
                                        // "scale3d(1, 1, sz)" => "scaleZ(sz)"
                                        token.text = b"scaleZ";
                                        args.swap(0, 4);
                                        args.truncate(1);
                                    }
                                }
                            }

                            "scalez" => {
                                // specifies a 3D scale operation using the [1,1,sz] scaling vector,
                                // where sz is given as the parameter.
                                if n == 1 {
                                    turn_percent_into_number_if_shorter(self.alloc, &mut args[0]);
                                }
                            }

                            "rotate3d" => {
                                // specifies a 3D rotation by the angle specified in last parameter
                                // about the [x,y,z] direction vector described by the first three
                                // parameters. A direction vector that cannot be normalized, such as
                                // [0,0,0], will cause the rotation to not be applied.
                                if n == 7 {
                                    args[6].turn_length_into_number_if_zero();
                                    if args[0].is_one() && args[2].is_zero() && args[4].is_zero() {
                                        // "rotate3d(1, 0, 0, angle)" => "rotateX(angle)"
                                        token.text = b"rotateX";
                                        args.swap(0, 6);
                                        args.truncate(1);
                                    } else if args[0].is_zero() && args[2].is_one() && args[4].is_zero() {
                                        // "rotate3d(0, 1, 0, angle)" => "rotateY(angle)"
                                        token.text = b"rotateY";
                                        args.swap(0, 6);
                                        args.truncate(1);
                                    }
                                }
                            }

                            "rotatex" => {
                                // same as rotate3d(1, 0, 0, <angle>).
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            "rotatey" => {
                                // same as rotate3d(0, 1, 0, <angle>).
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            "perspective" => {
                                // specifies a perspective projection matrix. This matrix scales
                                // points in X and Y based on their Z value, scaling points with
                                // positive Z values away from the origin, and those with negative Z
                                // values towards the origin. Points on the z=0 plane are unchanged.
                                // The parameter represents the distance of the z=0 plane from the
                                // viewer.
                                if n == 1 {
                                    args[0].turn_length_into_number_if_zero();
                                }
                            }

                            _ => {}
                        }

                        // Trim whitespace at the ends
                        if !args.is_empty() {
                            args[0].whitespace &= !WHITESPACE_BEFORE;
                            let last = args.len() - 1;
                            args[last].whitespace &= !WHITESPACE_AFTER;
                        }
                    }
                }
            }
        }

        tokens
    }
}
