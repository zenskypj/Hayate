use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, symbols::WellKnown,
};

const COORDINATES: [&str; 4] = ["x", "y", "z", "w"];
const DEFAULT_POINT: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor(bool),
    FromPoint(bool),
    Get(usize, bool),
    Set(usize),
    ToJson,
    Transform,
}

impl Realm {
    pub(super) fn install_geometry(&mut self) {
        let limits = self.limits;
        self.limits = super::Limits::default();
        let factory = self
            .evaluate_builtin(&super::scripts::GEOMETRY)
            .expect("geometry interfaces install cleanly");
        if let Value::Object(id) = factory {
            self.intrinsics.rect_factory = Some(id);
        }
        self.limits = limits;
        self.reset_budget();
    }

    pub(super) fn install_points(&mut self) {
        let readonly = self.builtin(ObjectKind::Ordinary);
        let mutable = self.builtin(ObjectKind::Ordinary);
        self.objects[mutable.0].prototype = Some(readonly);
        self.intrinsics.point_prototypes = [readonly, mutable];
        let tag = self.symbol_key(WellKnown::ToStringTag);
        let mut parent = None;
        for (name, prototype, mutable) in [
            ("DOMPointReadOnly", readonly, false),
            ("DOMPoint", mutable, true),
        ] {
            let constructor =
                self.function_builtin(name, 0, Native::Point(Method::Constructor(mutable)));
            self.link_constructor(constructor, prototype);
            if let Some(parent) = parent {
                self.objects[constructor.0].prototype = Some(parent);
            }
            parent = Some(constructor);
            self.define_global(name, constructor);
            self.objects[prototype.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[prototype.0]
                .descriptors
                .insert(tag.clone(), Attributes::data(false, false, true));
            self.install_point_method(constructor, "fromPoint", Method::FromPoint(mutable));
            for (index, name) in COORDINATES.into_iter().enumerate() {
                let getter = self.function_builtin(
                    &format!("get {name}"),
                    0,
                    Native::Point(Method::Get(index, mutable)),
                );
                let setter = mutable.then(|| {
                    let set = self.function_builtin(
                        &format!("set {name}"),
                        1,
                        Native::Point(Method::Set(index)),
                    );
                    Value::Object(set)
                });
                self.define_accessor(prototype, name, Value::Object(getter), setter, true);
            }
        }
        self.install_point_method(readonly, "toJSON", Method::ToJson);
        self.install_point_method(readonly, "matrixTransform", Method::Transform);
    }

    fn install_point_method(&mut self, owner: ObjectId, name: &str, method: Method) {
        let function = self.function_builtin(name, 0, Native::Point(method));
        self.objects[owner.0]
            .properties
            .insert(name.into(), Value::Object(function));
        self.objects[owner.0]
            .descriptors
            .insert(name.into(), Attributes::data(true, true, true));
    }

    pub(super) fn new_point(
        &mut self,
        coordinates: [f64; 4],
        mutable: bool,
    ) -> RuntimeResult<Value> {
        let point = self.object(ObjectKind::DomPoint(coordinates, mutable))?;
        self.objects[point.0].prototype =
            Some(self.intrinsics.point_prototypes[usize::from(mutable)]);
        Ok(Value::Object(point))
    }

    pub(super) fn construct_point(
        &mut self,
        mutable: bool,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut coordinates = DEFAULT_POINT;
        for (coordinate, argument) in coordinates.iter_mut().zip(arguments) {
            if !matches!(argument, Value::Undefined) {
                *coordinate = self.as_number(argument)?;
            }
        }
        self.new_point(coordinates, mutable)
    }

    pub(super) fn point_native(
        &mut self,
        method: Method,
        receiver: Value,
        argument: Value,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Constructor(_) => {
                return Err(
                    Error::new(ErrorKind::Type, "DOMPoint constructor requires new").into(),
                );
            }
            Method::FromPoint(mutable) => {
                require_dictionary(&argument)?;
                let mut coordinates = DEFAULT_POINT;
                for index in [3, 0, 1, 2] {
                    if let Some(value) = self.point_dict_number(&argument, COORDINATES[index])? {
                        coordinates[index] = value;
                    }
                }
                return self.new_point(coordinates, mutable);
            }
            _ => {}
        }
        let Value::Object(point) = receiver else {
            return Err(invalid_point());
        };
        let ObjectKind::DomPoint(coordinates, mutable) = self.objects[point.0].kind else {
            return Err(invalid_point());
        };
        match method {
            Method::Get(index, requires_mutable) if !requires_mutable || mutable => {
                Ok(Value::Number(coordinates[index]))
            }
            Method::Set(index) if mutable => {
                let value = self.as_number(argument)?;
                // Conversion can call script that changes another coordinate.
                if let ObjectKind::DomPoint(ref mut coordinates, _) = self.objects[point.0].kind {
                    coordinates[index] = value;
                }
                Ok(Value::Undefined)
            }
            Method::Get(..) | Method::Set(_) => Err(invalid_point()),
            Method::ToJson => {
                let data = self.object(ObjectKind::Ordinary)?;
                for (key, value) in COORDINATES.into_iter().zip(coordinates) {
                    self.create_data_property(data, key.into(), Value::Number(value))?;
                }
                Ok(Value::Object(data))
            }
            Method::Transform => {
                let (matrix, is_2d) = self.point_matrix(argument)?;
                let ObjectKind::DomPoint([x, y, z, w], _) = self.objects[point.0].kind else {
                    unreachable!();
                };
                let result = if is_2d && z == 0.0 && w == 1.0 {
                    [
                        matrix[0] * x + matrix[4] * y + matrix[12],
                        matrix[1] * x + matrix[5] * y + matrix[13],
                        0.0,
                        1.0,
                    ]
                } else {
                    std::array::from_fn(|row| {
                        matrix[row] * x
                            + matrix[4 + row] * y
                            + matrix[8 + row] * z
                            + matrix[12 + row] * w
                    })
                };
                self.new_point(result, true)
            }
            Method::Constructor(_) | Method::FromPoint(_) => unreachable!(),
        }
    }

    fn point_dict_number(&mut self, dictionary: &Value, key: &str) -> RuntimeResult<Option<f64>> {
        if dictionary.nullish() {
            return Ok(None);
        }
        let member = self.read_property(dictionary, &key.into())?;
        if matches!(member, Value::Undefined) {
            return Ok(None);
        }
        self.as_number(member).map(Some)
    }

    fn point_matrix(&mut self, dictionary: Value) -> RuntimeResult<([f64; 16], bool)> {
        require_dictionary(&dictionary)?;
        let planar = ["m11", "m12", "m21", "m22", "m41", "m42"];
        let indices = [0, 1, 4, 5, 12, 13];
        let mut aliases = [None; 6];
        for (index, name) in ["a", "b", "c", "d", "e", "f"].into_iter().enumerate() {
            aliases[index] = self.point_dict_number(&dictionary, name)?;
        }
        let mut matrix = [None; 16];
        for (index, name) in indices.into_iter().zip(planar) {
            matrix[index] = self.point_dict_number(&dictionary, name)?;
        }
        let is_2d = if dictionary.nullish() {
            Value::Undefined
        } else {
            self.read_property(&dictionary, &"is2D".into())?
        };
        for (index, name) in [
            (2, "m13"),
            (3, "m14"),
            (6, "m23"),
            (7, "m24"),
            (8, "m31"),
            (9, "m32"),
            (10, "m33"),
            (11, "m34"),
            (14, "m43"),
            (15, "m44"),
        ] {
            matrix[index] = self.point_dict_number(&dictionary, name)?;
        }
        for (index, alias) in indices.into_iter().zip(aliases) {
            if let (Some(value), Some(alias)) = (matrix[index], alias)
                && value != alias
                && !(value.is_nan() && alias.is_nan())
            {
                return Err(Error::new(ErrorKind::Type, "Conflicting matrix members").into());
            }
            matrix[index] = matrix[index].or(alias);
        }
        let matrix =
            std::array::from_fn(|i| matrix[i].unwrap_or(if i % 5 == 0 { 1.0 } else { 0.0 }));
        let compatible = [2, 3, 6, 7, 8, 9, 11, 14]
            .into_iter()
            .all(|i| matrix[i] == 0.0)
            && matrix[10] == 1.0
            && matrix[15] == 1.0;
        if !compatible && is_2d.truthy() {
            return Err(
                Error::new(ErrorKind::Type, "A 2D matrix cannot contain 3D components").into(),
            );
        }
        Ok((
            matrix,
            compatible && (matches!(is_2d, Value::Undefined) || is_2d.truthy()),
        ))
    }
}

fn require_dictionary(value: &Value) -> RuntimeResult<()> {
    if value.nullish() || matches!(value, Value::Object(_)) {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::Type,
            "Point and matrix dictionaries must be objects",
        )
        .into())
    }
}

fn invalid_point() -> super::Fault {
    Error::new(ErrorKind::Type, "DOMPoint receiver required").into()
}
